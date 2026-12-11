import "./firebase";
import { signInWithGoogle } from "./firebase";
import { DemoMechanicsChats, DemoProfileSummary } from "./components/DemoContent";
import MechanicsScreen from "./components/MechanicsScreen";
import DerivativesResearchPanel from "./components/DerivativesResearchPanel";
import MarketCoveragePanel from "./components/MarketCoveragePanel";
import PaymentsPage from "./components/PaymentsPage";
import TradingChart from "./components/TradingChart";
import { Fragment, useEffect, useMemo, useRef, useState,  } from "react";
import { clearQoinPrivateCache } from "@qoin/cache";

import { type QoinUser, requestQoinEmailCode, verifyQoinEmailCode, signOutQoinUser, subscribeQoinAuth, getQoinArchivedSymbols, saveQoinArchivedSymbols, getQoinBrokerSelections, saveQoinBrokerSelections } from "@qoin/core";
import { getQoinWalletBalance, getQoinAlgorithmDecision, getQoinAlgorithmSelections, saveQoinAlgorithmSelection, getQoinMarketState, getQoinMarketDataCoverage, getQoinDatasetManifests, runQoinPortfolioResearch, getInstrumentVector, getInstrumentVectorHistory, getQoinEvents, getQoinSetLedger, getQoinInstruments, getQoinStocksInstruments, getQoinStrategy, getQoinAlgorithmCatalogue, getQoinBrokerCatalogue, getQoinBrokerReadiness, getQoinBrokerAccounts, getQoinExnessConnection, getQoinNotifications, getQoinNotificationPreferences, updateQoinNotificationPreferences, recordQoinNotification, markQoinNotificationsRead, startQoinBacktestJob, getQoinBacktestJob, runQoinStatePacedBacktest, pauseQoinBacktestJob, resumeQoinBacktestJob, stopQoinBacktestJob, runQoinWalkForwardBacktest, getQoinResearchExperiments, saveQoinResearchExperiment, getQoinOperatingCycle, configureQoinOperatingCycle, startQoinOperatingCycle, stopQoinOperatingCycle, getQoinPaperSession, type QoinOperatingCycleConfig, type QoinOperatingCycleSnapshot, type QoinPaperSessionSnapshot, subscribeQoinStream, QOIN_FEATURE_NAMES, type QoinAlgorithmCatalogue, type QoinVectorDecision, type QoinVectorHistory, type QoinMarketState, type QoinMarketDataCoverage, type QoinDatasetManifest, type QoinPortfolioResearchReport, type QoinInstrument, type QoinStreamUpdate, type QoinMarketEvent, type QoinSetLedger, type QoinStrategy, type QoinBacktestResult, type QoinStatePacedBacktestResult, type QoinReplayFrame, type QoinWalkForwardResult, type QoinResearchExperiment, type QoinNotificationPreferences, type QoinBrokerAccount } from "@qoin/core";

const EXNESS_CURRENCY_CODES = new Set([
  "USD", "EUR", "GBP", "JPY", "CHF", "CAD", "AUD", "NZD", "SGD", "HKD",
  "NOK", "SEK", "DKK", "PLN", "CZK", "HUF", "TRY", "ZAR", "MXN", "CNH",
  "CNY", "THB", "ILS", "AED", "SAR",
]);

function classifyExnessInstrument(rawSymbol: string): QoinInstrument["asset_class"] | null {
  const symbol = rawSymbol.trim().toUpperCase();
  if (/^(BTC|ETH|SOL|XRP|LTC|ADA|DOGE|BCH|DOT|AVAX)/.test(symbol)) return "Crypto";
  if (/^(XAU|XAG|USOIL|UKOIL|XNG|XPT|XPD|NATGAS|WTI|BRENT)/.test(symbol)) return "Commodities";
  if (/^(US30|US500|SPX500|NAS100|USTEC|DE30|GER40|UK100|JP225|AUS200|EU50|FR40|HK50|CH20|ES35)/.test(symbol)) return "Indices";
  if (/^[A-Z]{6}$/.test(symbol) &&
      EXNESS_CURRENCY_CODES.has(symbol.slice(0, 3)) &&
      EXNESS_CURRENCY_CODES.has(symbol.slice(3, 6))) return "FX";
  // A short alphabetic ticker can be a single-stock CFD. Do not treat every
  // unrecognized Exness instrument as FX: that mislabels indices and shares.
  if (/^[A-Z]{1,5}$/.test(symbol)) return "Equities";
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
  archived: boolean;
  color: string;
  demo?: boolean;
};

type Tab = "Archive" | "Explore";
type InstrumentMode = "live" | "backtest";
type ExploreComment = { id:string; author:string; body:string; createdAt:number };
type ExploreSocialState = { liked:boolean; likes:number; comments:ExploreComment[] };
function loadExploreSocialState():Record<string,ExploreSocialState>{try{const raw=window.localStorage.getItem("qoin:explore-social:v1");if(!raw)return {};const parsed:unknown=JSON.parse(raw);if(!parsed||typeof parsed!=="object"||Array.isArray(parsed))return {};return Object.fromEntries(Object.entries(parsed).map(([key,value])=>{const item=value as Partial<ExploreSocialState>;return [key,{liked:Boolean(item?.liked),likes:Math.max(0,Number(item?.likes)|| (item?.liked?1:0)),comments:Array.isArray(item?.comments)?item.comments.filter((c):c is ExploreComment=>Boolean(c&&typeof c.id==="string"&&typeof c.author==="string"&&typeof c.body==="string"&&typeof c.createdAt==="number")):[]}]}))}catch{return {}}}

async function researchFingerprint(value: unknown): Promise<string> {
  const serialized = JSON.stringify(value);
  if (serialized === undefined) throw new Error("Research result could not be fingerprinted.");
  const encoded = new TextEncoder().encode(serialized);
  const digest = await window.crypto.subtle.digest("SHA-256", encoded);
  return Array.from(new Uint8Array(digest), (byte) => byte.toString(16).padStart(2, "0")).join("");
}

function buildExploreStockItems(registry: Instrument[]): Instrument[] {
  return registry.filter(item => item.market === "Equities");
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

const QOIN_FEATURE_SHORT_NAMES = ["OFI", "LQTY", "VOL", "FUND", "OIΔ", "LIQ", "BASIS"] as const;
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
  const motionTimerRef = useRef<ReturnType<typeof window.setTimeout> | null>(null);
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
        <path d="M10 8V90H94" fill="none" stroke="#4b82bd" strokeWidth=".8" />
        <path d="M10 90L94 90 M10 90L10 8" stroke="#4b82bd" strokeWidth=".5" strokeDasharray="2 2" />
        {points.length > 1 && <polyline points={trajectory} fill="none" stroke="#82b7ff" strokeWidth="1.1" strokeLinejoin="round" />}
        {nativeMotion.length ? nativeMotion.map((item) => <circle key={item.id} cx={10 + (item.x + 1) * 40} cy={90 - (item.y + 1) * 40} r="1.25" fill="#82b7ff" opacity=".78" style={{ transition: "cx 420ms ease, cy 420ms ease" }} />) : history.map((item, index) => { const [px, py] = project(item); return <circle key={item.stored_at || index} cx={px} cy={py} r="1.5" fill="#82b7ff" />; })}
        {decision?.decision_vector ? <><line x1="10" y1="90" x2={x} y2={y} stroke="#82b7ff" strokeWidth="1.8" /><circle cx={x} cy={y} r="3.8" fill="#82b7ff" stroke="white" strokeWidth="1.2" /><circle cx="10" cy="90" r="2" fill="#91a2b9" /></> : <text x="50" y="48" textAnchor="middle" fill="#91a2b9" fontSize="5">NO VECTOR YET</text>}
      </svg>
      <div className="axis-label axis-top">BEARISH COMPONENT ↑</div>
      <div className="axis-label axis-bottom">BULLISH COMPONENT →</div>
    </div>
  );
}

function FeatureSpace({ decision }: { decision: QoinVectorDecision | null }) {
  const labels = QOIN_FEATURE_SHORT_NAMES;
  const rawValues = QOIN_FEATURE_NAMES.map((name) => decision?.features?.[name]);
  const values = rawValues.map((value) => value == null ? null : Math.max(-1, Math.min(1, value / 3)));
  const coordinates = values.map((value, index) => {
    if (value == null) return null;
    const angle = (-Math.PI / 2) + index * (Math.PI * 2 / labels.length);
    const radius = 18 + value * 14;
    return [50 + Math.cos(angle) * radius, 50 + Math.sin(angle) * radius] as const;
  });
  const completeProfile = coordinates.every((point) => point !== null);
  const polygon = coordinates.filter((point): point is readonly [number, number] => point !== null).map((point) => point.join(",")).join(" ");
  return <section className="feature-space-panel">
    <div className="attention-heading"><strong>Seven-force feature space</strong><span>Normalized engine inputs · not a learned embedding</span></div>
    <svg viewBox="0 0 100 100" role="img" aria-label="Seven-force normalized feature profile">
      {[14, 24, 34].map((radius) => <polygon key={radius} points={labels.map((_, i) => {
        const angle = -Math.PI / 2 + i * (Math.PI * 2 / labels.length);
        return (50 + Math.cos(angle) * radius) + "," + (50 + Math.sin(angle) * radius);
      }).join(" ")} fill="none" stroke="rgba(255,255,255,.10)" strokeWidth=".5" />)}
      {labels.map((label, i) => {
        const angle = -Math.PI / 2 + i * (Math.PI * 2 / labels.length);
        return <g key={label}><line x1="50" y1="50" x2={50 + Math.cos(angle) * 35} y2={50 + Math.sin(angle) * 35} stroke="rgba(255,255,255,.10)" strokeWidth=".5" /><text x={50 + Math.cos(angle) * 43} y={50 + Math.sin(angle) * 43} textAnchor="middle" dominantBaseline="middle" fill="#91a2b9" fontSize="4.5">{label}</text></g>;
      })}
      {completeProfile && <><polygon points={polygon} fill="#4b82bd" fillOpacity=".16" stroke="#82b7ff" strokeWidth="1.2" />{coordinates.map((point,i) => point ? <circle key={labels[i]} cx={point[0]} cy={point[1]} r="1.8" fill="#82b7ff" /> : null)}</>}
      {!completeProfile && <text x="50" y="52" textAnchor="middle" fill="#91a2b9" fontSize="5">{decision ? "INCOMPLETE INPUTS" : "NO FEATURE VECTOR"}</text>}
    </svg>
    <div className="feature-space-values">{labels.map((label,index) => <span key={label} title={explainQoinFeature(QOIN_FEATURE_NAMES[index])}>{label} <strong>{rawValues[index]?.toFixed(3) ?? "—"}</strong></span>)}</div>
    <p className="disclaimer">OFI = trade buying/selling pressure · LQTY = visible order-book balance · VOL = price movement range · FUND = derivatives funding · OIΔ = change in open positions · LIQ = forced liquidations · BASIS = spot/derivatives price gap. Missing inputs stay blank.</p>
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
    <div className="attention-heading"><strong>Decision insight · plain-language reading</strong><span>{decision?.input_event?.event_ts_ms ? new Date(decision.input_event.event_ts_ms).toLocaleString() : "No source timestamp"}</span></div>
    {decision ? <>
      <div className="decision-insight-summary"><span>Stored engine assessment</span><strong>{decision.action?.toUpperCase() || "WAITING"}</strong><small>Research only · no order submitted</small></div>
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

function MeasureLedgerDecisionPanel({decision}:{decision:QoinVectorDecision|null}) {
  const components=Object.entries(decision?.measure_components||{});
  return <section className="decision-trace-panel" aria-label="V2 measure theory algorithm decision">
    <div className="attention-heading"><strong>V2 · Measure Theory + Ledger</strong><span>{decision?.strategy_version||"measure-ledger-v2"}</span></div>
    <p className="disclaimer">Independent empirical-measure engine. Counting measure, trade-size measure and observed temporal relations remain separate; missing observations are not imputed. Temporal precedence is not a causal claim.</p>
    <div className="engine-metrics">
      <div><span>Decision</span><strong>{decision?.action?.toUpperCase()||"WAIT"}</strong></div>
      <div><span>Normalized measure score</span><strong>{decision?.score?.toFixed(4)??"—"}</strong></div>
      <div><span>Measure weight observed</span><strong>{decision?.measure_weight_total?.toFixed(2)??"—"}</strong></div>
      <div><span>Event universe</span><strong>{decision?.diagnostics?.universe_count??"—"}</strong></div>
    </div>
    <div className="contribution-panel"><div className="attention-heading"><strong>Empirical measure contributions</strong><span>Observed dimensions only</span></div>
      {components.length?components.map(([name,item])=><div className="contribution-row" key={name}><strong>{name.replaceAll("_"," ")}</strong><span>Measure {item.value.toFixed(4)}</span><span>Weight {item.weight.toFixed(2)} · contribution {item.weighted_value.toFixed(4)}</span></div>):<p className="disclaimer">Waiting for sufficient valid event evidence.</p>}
    </div>
    <p className="disclaimer">{decision?.reason||"No V2 decision is available yet."}</p>
    {decision?.diagnostics&&<pre>{JSON.stringify(decision.diagnostics,null,2)}</pre>}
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
      id: "decision:" + (decision.input_event?.event_id || decision.strategy_version || decision.symbol),
      timestamp: decision.input_event?.event_ts_ms ?? null,
      kind: "decision" as const,
      title: "Latest engine evaluation · " + (decision.action || "wait").toUpperCase(),
      summary: decision.reason || "No rationale was supplied by the engine.",
      reference: decision.input_event?.event_id || "Source event reference unavailable",
    }] : []),
  ].sort((left, right) => (right.timestamp ?? -1) - (left.timestamp ?? -1)).slice(0, 40);
  const formatTime = (value: number | null) => value != null && Number.isFinite(value) ? new Date(value).toLocaleString() : "Timestamp unavailable";
  return <section aria-label="Research decision and evidence ledger" style={{ display: "grid", gap: 12, padding: 16, border: "1px solid rgba(255,255,255,.045)", borderRadius: 16, background: "#FFFFFF" }}>
    <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 12, flexWrap: "wrap" }}>
      <div><strong style={{ color: "#eaf2ff", fontSize: 14 }}>Decision &amp; evidence ledger</strong><p style={{ margin: "4px 0 0", color: "#91a2b9", fontSize: 10 }}>A readable history of engine evaluations and their recorded market evidence.</p></div>
      <span style={{ color: "#82b7ff", fontSize: 10, fontWeight: 800 }}>{records.length} RECORDS</span>
    </div>
    {records.length ? <div style={{ display: "grid", gap: 8 }}>
      {records.map((record) => <details key={record.id} style={{ padding: "11px 12px", border: "1px solid rgba(255,255,255,.045)", borderRadius: 11, background: record.kind === "decision" ? "#FFFFFF" : "#FFFFFF" }}>
        <summary style={{ display: "flex", alignItems: "center", gap: 9, cursor: "pointer", listStyle: "none", flexWrap: "wrap" }}>
          <span style={{ minWidth: 76, color: record.kind === "decision" ? "#82b7ff" : "#91a2b9", fontSize: 9, fontWeight: 800, textTransform: "uppercase" }}>{record.kind}</span>
          <strong style={{ flex: "1 1 180px", color: "#cbd8eb", fontSize: 11, textTransform: "capitalize" }}>{record.title}</strong>
          <small style={{ color: "#91a2b9", fontSize: 9 }}>{formatTime(record.timestamp)}</small>
        </summary>
        <p style={{ margin: "9px 0 5px", color: "#c5d0c7", fontSize: 10, lineHeight: 1.5 }}>{record.summary}</p>
        <small style={{ color: "#91a2b9", fontSize: 9 }}>Source reference · {record.reference}</small>
      </details>)}
    </div> : <div style={{ padding: 16, borderRadius: 11, background: "#FFFFFF", color: "#91a2b9", fontSize: 11 }}>No persisted evidence or decision records are available for this instrument yet.</div>}
    <p style={{ margin: 0, color: "#91a2b9", fontSize: 9, lineHeight: 1.5 }}>Read-only research history. These entries reflect records currently returned by the API; this view does not claim that set relationships or ledger-grade immutable audit storage are implemented.</p>
  </section>;
}


function SetLedgerPanel({ ledger, status }: { ledger: QoinSetLedger | null; status: string }) {
  const firstSet = ledger?.sets[0];
  const secondSet = ledger?.sets[1];
  const firstMembers = new Set(firstSet?.member_event_ids ?? []);
  const secondMembers = new Set(secondSet?.member_event_ids ?? []);
  const intersectionCount = [...firstMembers].filter((id) => secondMembers.has(id)).length;
  const unionCount = new Set([...firstMembers, ...secondMembers]).size;
  const overlapMatrix = (ledger?.sets ?? []).map((set) => (ledger?.sets ?? []).map((other) => {
    const otherMembers = new Set(other.member_event_ids);
    const count = set.member_event_ids.filter((id) => otherMembers.has(id)).length;
    const denominator = Math.min(set.measure.counting_measure, other.measure.counting_measure);
    return { count, intensity: denominator > 0 ? count / denominator : 0 };
  }));
  return <section aria-label="Version 2 set and relation ledger" style={{ display: "grid", gap: 12, padding: 16, border: "1px solid rgba(255,255,255,.045)", borderRadius: 16, background: "#FFFFFF", color: "#eaf2ff" }}>
    <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 10, flexWrap: "wrap" }}>
      <div><strong style={{ fontSize: 14 }}>Version 2 · Set &amp; relation ledger</strong><p style={{ margin: "4px 0 0", color: "#91a2b9", fontSize: 10 }}>Finite sets derived from persisted source events; separate from V1 signal calculations.</p></div>
      <span style={{ color: "#82b7ff", fontSize: 9, fontWeight: 800 }}>RESEARCH · READ ONLY</span>
    </div>
    <p aria-live="polite" style={{ margin: 0, color: "#91a2b9", fontSize: 9 }}>{status}</p>
    {!ledger ? <p style={{ margin: 0, color: "#91a2b9", fontSize: 11 }}>{status}</p> : <>
      <div style={{ display: "flex", gap: 14, flexWrap: "wrap", color: "#91a2b9", fontSize: 10 }}>
        <span>Universe <strong style={{ color: "#eaf2ff" }}>{ledger.universe_count}</strong></span>
        {ledger.source_event_count != null ? <span>Source events <strong style={{ color: "#eaf2ff" }}>{ledger.source_event_count}</strong></span> : null}
        {ledger.durable_observation_count != null ? <span>Durable observations <strong style={{ color: "#eaf2ff" }}>{ledger.durable_observation_count}</strong></span> : null}
        {ledger.durable_relation_count != null ? <span>Stored relation records <strong style={{ color: "#eaf2ff" }}>{ledger.durable_relation_count}</strong></span> : null}
        {ledger.durable_history_complete != null ? <span>History <strong style={{ color: ledger.durable_history_complete ? "#82b7ff" : "#9299a5" }}>{ledger.durable_history_complete ? "complete" : "incomplete"}</strong></span> : null}
        {ledger.relation_coverage_complete != null ? <span>Relation coverage <strong style={{ color: ledger.relation_coverage_complete ? "#82b7ff" : "#9299a5" }}>{ledger.relation_coverage_complete ? "complete" : "bounded"}</strong></span> : null}
        <span>Sets <strong style={{ color: "#eaf2ff" }}>{ledger.sets.length}</strong></span>
        <span>Relations <strong style={{ color: "#eaf2ff" }}>{ledger.relations.length}</strong></span>
        <span>Invalid skipped <strong style={{ color: "#eaf2ff" }}>{ledger.skipped_invalid_events}</strong></span>
        <span>Limit <strong style={{ color: "#eaf2ff" }}>{ledger.requested_limit}</strong></span>
      </div>
      {ledger.universe_truncated ? <p style={{ margin: 0, color: "#9299a5", fontSize: 9 }}>Universe capped at {ledger.requested_limit} source documents. Measures and relations below apply only to this returned sample.</p> : null}
      {firstSet && secondSet ? <div className="set-relationship-visual" aria-label="Observed membership overlap between the first two backend evidence sets">
        <div className="set-venn-wrap">
          <svg viewBox="0 0 320 150" role="img" aria-label={firstSet.label + " and " + secondSet.label + " observed set intersection"}>
            <circle cx="119" cy="72" r="54" fill="#82b7ff" fillOpacity=".24" stroke="#82b7ff" strokeWidth="1.5"/>
            <circle cx="201" cy="72" r="54" fill="#82b7ff" fillOpacity=".24" stroke="#82b7ff" strokeWidth="1.5"/>
            <text x="88" y="17" textAnchor="middle" fill="#82b7ff" fontSize="9" fontWeight="700">{firstSet.label.slice(0,20)}</text>
            <text x="232" y="17" textAnchor="middle" fill="#82b7ff" fontSize="9" fontWeight="700">{secondSet.label.slice(0,20)}</text>
            <text x="91" y="76" textAnchor="middle" fill="currentColor" fontSize="14" fontWeight="700">{Math.max(0, firstSet.measure.counting_measure - intersectionCount)}</text>
            <text x="160" y="76" textAnchor="middle" fill="currentColor" fontSize="14" fontWeight="700">{intersectionCount}</text>
            <text x="229" y="76" textAnchor="middle" fill="currentColor" fontSize="14" fontWeight="700">{Math.max(0, secondSet.measure.counting_measure - intersectionCount)}</text>
            <text x="160" y="139" textAnchor="middle" fill="#91a2b9" fontSize="8">Exclusive · shared · exclusive</text>
          </svg>
          <div className="set-union-total"><span>Union cardinality</span><strong>{unionCount}</strong></div>
        </div>
        <p className="set-venn-note">Observed event-ID membership overlap. Circle areas are illustrative and are not scaled to set size.</p>
      </div> : null}
      <section className="set-cardinality-map" aria-label="Observed cardinality of all backend sets">
        <div className="attention-heading"><strong>Set measure map</strong><span>Counting measure · |A|</span></div>
        <div className="set-cardinality-axis"><span>0</span><span>{ledger.universe_count} events in universe</span></div>
        {ledger.sets.map((item) => <div className="set-cardinality-row" key={item.set_id}>
          <span title={item.label}>{item.label}</span>
          <div className="set-cardinality-track"><i style={{width: ledger.universe_count ? (item.measure.counting_measure / ledger.universe_count * 100) + "%" : "0%"}} /></div>
          <strong>{item.measure.counting_measure}</strong>
        </div>)}
        <p className="set-venn-note">Bars are exact cardinalities from returned event IDs. A zero-length bar means the set has no observed members in this universe.</p>
      </section>
      <section className="set-overlap-map" aria-label="Pairwise set intersection matrix">
        <div className="attention-heading"><strong>Set intersection matrix</strong><span>Each cell shows |A ∩ B|</span></div>
        <div className="set-overlap-scroll">
          <div className="set-overlap-grid" style={{gridTemplateColumns: `104px repeat(${ledger.sets.length}, minmax(24px, 1fr))`}}>
            <span className="set-overlap-corner">A ∩ B</span>
            {ledger.sets.map((item) => <span className="set-overlap-heading" key={"col-"+item.set_id} title={item.label}>{item.set_id.split("_").map((part)=>part[0]).join("").toUpperCase()}</span>)}
            {ledger.sets.map((item,rowIndex) => <Fragment key={"row-"+item.set_id}>
              <span className="set-overlap-row-label" title={item.label}>{item.label}</span>
              {ledger.sets.map((other,columnIndex) => {
                const cell=overlapMatrix[rowIndex][columnIndex];
                return <span key={other.set_id} className="set-overlap-cell" title={item.label+" ∩ "+other.label+" = "+cell.count} style={{backgroundColor: `rgba(104,169,255,${0.06+cell.intensity*0.42})`}}>{cell.count}</span>;
              })}
            </Fragment>)}
          </div>
        </div>
        <p className="set-venn-note">Intersection counts are computed from shared event IDs, not inferred from the visual layout. Stronger cells mean a larger share of the smaller set is shared.</p>
      </section>
      <section className="relation-flow-map" aria-label="Observed temporal relation graph">
        <div className="attention-heading"><strong>Relation flow</strong><span>Source set → target set · observed edges</span></div>
        {ledger.relations.map((item) => <div className="relation-flow-row" key={item.relation_id}>
          <span>{item.source_set.replaceAll("_"," ")}</span>
          <svg viewBox="0 0 100 24" role="img" aria-label={item.edge_count + " observed temporal precedence edges"}>
            <defs><marker id={"relation-arrow-" + item.relation_id} markerWidth="5" markerHeight="5" refX="4" refY="2.5" orient="auto"><path d="M0 0L5 2.5L0 5Z" fill="#82b7ff"/></marker></defs>
            <circle cx="7" cy="12" r="4" fill="#82b7ff"/><line x1="12" y1="12" x2="87" y2="12" stroke="#82b7ff" strokeWidth={item.edge_count ? "1.5" : ".7"} strokeDasharray={item.edge_count ? "none" : "2 2"} markerEnd={"url(#relation-arrow-" + item.relation_id + ")"} opacity={item.edge_count ? "1" : ".45"}/><circle cx="93" cy="12" r="4" fill="#82b7ff"/>
            <text x="50" y="8" textAnchor="middle" fill="#c5d0c7" fontSize="5">{item.edge_count} edges</text>
          </svg>
          <span>{item.target_set.replaceAll("_"," ")}</span>
        </div>)}
        <p className="set-venn-note">An arrow means at least one ordered pair exists within the configured time window. It does not imply causation.</p>
      </section>
      <div style={{ display: "grid", gap: 7 }}>
        <strong style={{ fontSize: 11 }}>Set membership &amp; measure</strong>
        {ledger.sets.map((item) => <details key={item.set_id} style={{ padding: "9px 10px", borderRadius: 10, background: "#FFFFFF", border: "1px solid rgba(255,255,255,.045)" }}>
          <summary style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 8, cursor: "pointer", fontSize: 10 }}>
            <span>{item.label}</span><strong style={{ color: "#82b7ff" }}>{item.measure.counting_measure} members</strong>
          </summary>
          <p style={{ margin: "7px 0 4px", color: "#91a2b9", fontSize: 9 }}>Counting measure · {item.measure.counting_measure} events · trade-size measure {item.measure.trade_size_measure.toFixed(6)} {item.measure.trade_size_unit} · observed {item.measure.trade_size_observed_count} / missing {item.measure.trade_size_missing_count}</p>
          <p style={{ margin: 0, color: "#91a2b9", fontSize: 8, overflowWrap: "anywhere" }}>Members: {item.member_event_ids.slice(0, 8).join(", ") || "∅"}{item.member_event_ids.length > 8 ? " … +" + (item.member_event_ids.length - 8) + " more" : ""}</p>
        </details>)}
      </div>
      <div style={{ display: "grid", gap: 7 }}>
        <strong style={{ fontSize: 11 }}>Temporal relations</strong>
        {ledger.relations.map((item) => <details key={item.relation_id} style={{ padding: "9px 10px", borderRadius: 10, background: "#FFFFFF", border: "1px solid rgba(255,255,255,.045)" }}>
          <summary style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 8, cursor: "pointer", fontSize: 10 }}>
            <span>{item.label}</span><strong style={{ color: "#82b7ff" }}>{item.edge_count} edges</strong>
          </summary>
          <p style={{ margin: "7px 0 4px", color: "#91a2b9", fontSize: 9 }}>Window {item.window_ms} ms · mean lag {item.mean_lag_ms == null ? "—" : item.mean_lag_ms.toFixed(1) + " ms"}</p>
          <p style={{ margin: "0 0 6px", color: "#91a2b9", fontSize: 8 }}>{item.interpretation}</p>
          {item.edges.slice(0, 8).map((edge, index) => <p key={item.relation_id + index} style={{ margin: "3px 0", color: "#c5d0c7", fontSize: 8, overflowWrap: "anywhere" }}>{edge.from_event_id} → {edge.to_event_id} · {edge.lag_ms} ms</p>)}
          {item.edge_count > 8 ? <small style={{ color: "#91a2b9" }}>Showing 8 of {item.edge_count} relation edges{item.edges_truncated ? " (sample capped at 100)" : ""}</small> : null}
        </details>)}
      </div>
      <div style={{ display: "grid", gap: 4 }}>
        {ledger.limitations.map((item) => <p key={item} style={{ margin: 0, color: "#91a2b9", fontSize: 8, lineHeight: 1.45 }}>• {item}</p>)}
      </div>
      <small style={{ color: "#91a2b9", fontSize: 8 }}>Schema {ledger.schema_version} · {ledger.persistence}</small>
    </>}
  </section>;
}

function CardContributionGraph({decision,algorithmId}:{decision?:QoinVectorDecision;algorithmId:string}){
 const ledger=algorithmId==="qoin-measure-ledger-v2";
 const values=ledger?Object.entries(decision?.measure_components||{}).map(([name,item])=>({name,value:item.weighted_value})):(decision?.feature_trace||[]).filter(x=>x.directional_contribution!=null).map(x=>({name:x.name,value:x.directional_contribution??0}));
 const rows=values.filter(x=>Number.isFinite(x.value)).slice(0,7),max=Math.max(.000001,...rows.map(x=>Math.abs(x.value)));
 return <section className="qoin-card-graph"><div className="qoin-card-graph-heading"><strong>{ledger?"Measure contributions":"Force contributions"}</strong><span>{rows.length?"ENGINE OUTPUT":"AWAITING DATA"}</span></div>{rows.length?<svg viewBox="0 0 280 92" role="img" aria-label="Signed engine contribution graph"><line x1="114" y1="5" x2="114" y2="78" stroke="currentColor" opacity=".28" strokeDasharray="2 3"/>{rows.map((item,i)=>{const y=7+i*10,w=Math.min(76,Math.abs(item.value)/max*76),positive=item.value>=0;return <g key={item.name}><text x="108" y={y+6} textAnchor="end" fontSize="6.5" fill="currentColor">{item.name.replaceAll("_"," ").slice(0,15)}</text><rect x={positive?114:114-w} y={y} width={w} height="6" rx="2" fill={positive?"#82b7ff":"#b4bac4"}/><text x="197" y={y+6} fontSize="6.5" fill="currentColor">{item.value.toFixed(3)}</text></g>})}<text x="114" y="89" textAnchor="middle" fontSize="5.5" fill="currentColor">ZERO</text></svg>:<p>Graph appears when the selected engine returns measured inputs.</p>}</section>
}
function historicalProviderId(provider: string, venue: string): string {
  const id=provider.trim().toLowerCase();
  const venueId=venue.trim().toLowerCase();
  if(id.startsWith("mt5_")) return id;
  if(id.includes("exness")) return "exness_public_tick_history";
  if(id.includes("binance")) return "binance_usdm";
  if(["fxpesa","hfm","xm","fxtm"].includes(venueId)) return "mt5_"+venueId;
  return id;
}
function historicalDataMode(provider: string, venue: string): "trade_level"|"proxy" {
  const id=historicalProviderId(provider,venue);
  return id==="exness_public_tick_history"||id.startsWith("mt5_")?"proxy":"trade_level";
}

function BacktestPanel({ symbol, venue, provider, algorithmId, algorithmVersion, algorithmName, assetClass, quoteCurrency, authenticated, onRequireAuth, onPersistResearch }: { symbol: string; venue: string; provider: string; algorithmId: string; algorithmVersion: string; algorithmName: string; assetClass: string; quoteCurrency: string; authenticated: boolean; onRequireAuth: () => void; onPersistResearch?: (manifest: Record<string, unknown>, result: Record<string, unknown>) => Promise<void> }) {
  const [capital,setCapital]=useState("10000");
  const [fee,setFee]=useState("10");
  const [slippage,setSlippage]=useState("5");
  const [latency,setLatency]=useState("0");
  const [participation,setParticipation]=useState("0.1");
  const [impact,setImpact]=useState("5");
  const [from,setFrom]=useState("");
  const [to,setTo]=useState("");
  const [result,setResult]=useState<QoinBacktestResult|null>(null);
  const [walkForwardResult,setWalkForwardResult]=useState<QoinWalkForwardResult|null>(null);
  const [walkForwardStatus,setWalkForwardStatus]=useState("");
  const [walkForwardBusy,setWalkForwardBusy]=useState(false);
  const [trainDays,setTrainDays]=useState("60");
  const [testDays,setTestDays]=useState("14");
  const [stepDays,setStepDays]=useState("14");
  const [coverage,setCoverage]=useState<QoinMarketDataCoverage|null>(null);
  const [dataSource,setDataSource]=useState<"historical"|"live">("historical");
  const [coverageError,setCoverageError]=useState("");
  const [datasetManifests,setDatasetManifests]=useState<QoinDatasetManifest[]>([]);
  const [manifestError,setManifestError]=useState("");
  const [portfolioResult,setPortfolioResult]=useState<QoinPortfolioResearchReport|null>(null);
  const [portfolioStatus,setPortfolioStatus]=useState("");
  const [portfolioBusy,setPortfolioBusy]=useState(false);
  const [status,setStatus]=useState("");
  const [mechanicsOpen,setMechanicsOpen]=useState(false);
  const [statePacedProvider,setStatePacedProvider]=useState(historicalProviderId(provider,venue));
  const [statePacedDatasetId,setStatePacedDatasetId]=useState("");
  const [statePacedMode,setStatePacedMode]=useState<"trade_level"|"proxy">(historicalDataMode(provider,venue));
  const [statePacedBusy,setStatePacedBusy]=useState(false);
  const [statePacedStatus,setStatePacedStatus]=useState("");
  const [statePacedResult,setStatePacedResult]=useState<QoinStatePacedBacktestResult|null>(null);
  useEffect(()=>{setStatePacedProvider(historicalProviderId(provider,venue));setStatePacedMode(provider.toLowerCase().includes("exness")?"proxy":"trade_level");setStatePacedResult(null);},[provider,symbol,venue]);
  const runStatePaced=async()=>{
    if(!authenticated){onRequireAuth();return;}
    setStatePacedBusy(true);setStatePacedStatus("");setStatePacedResult(null);
    try{
      const fromMs=from?Date.parse(from):coverage?.first_event_ts_ms;
      const toMs=to?Date.parse(to):coverage?.last_event_ts_ms;
      if(!Number.isFinite(fromMs)||!Number.isFinite(toMs)||!fromMs||!toMs||fromMs<=0||toMs<=fromMs)throw new Error("Choose a valid bounded historical range with stored events.");
      if(!statePacedProvider.trim())throw new Error("Enter the exact provider identifier stored with the historical events.");
      const output=await runQoinStatePacedBacktest({
        provider:statePacedProvider.trim(),dataset_id:statePacedDatasetId.trim()||undefined,
        symbol,venue,range_start_ms:fromMs,range_end_ms:toMs,data_mode:statePacedMode,max_events:250000
      });
      setStatePacedResult(output);
      setStatePacedStatus("Mongo historical replay completed with the shared state-paced engine. Decision-only; no orders were submitted.");
    }catch(error){setStatePacedStatus(error instanceof Error?error.message:"State-paced historical replay failed.");}
    finally{setStatePacedBusy(false);}
  };
  useEffect(()=>{
    let active=true;
    setCoverage(null);setCoverageError("");
    getQoinMarketDataCoverage(symbol,venue).then(value=>{if(active)setCoverage(value);})
      .catch(error=>{if(active)setCoverageError(error instanceof Error?error.message:"Historical data coverage unavailable");});
    return()=>{active=false;};
  },[symbol,venue]);
  useEffect(()=>{
    let active=true;
    setDatasetManifests([]);setManifestError("");
    getQoinDatasetManifests({symbol,venue,limit:5})
      .then(value=>{if(active)setDatasetManifests(value.items);})
      .catch(error=>{if(active)setManifestError(error instanceof Error?error.message:"Dataset quality information unavailable");});
    return()=>{active=false;};
  },[symbol,venue]);
  const [busy,setBusy]=useState(false);
  const [jobId,setJobId]=useState<string|null>(null);
  const [jobState,setJobState]=useState("");
  const [jobProgress,setJobProgress]=useState(0);
  const [jobTotal,setJobTotal]=useState(0);
  const pauseReplay = async () => {
    if (!jobId) return;
    try { const response=await pauseQoinBacktestJob(jobId); setJobState(response.status); }
    catch(error) { setStatus(error instanceof Error?error.message:"Could not pause replay."); }
  };
  const resumeReplay = async () => {
    if (!jobId) return;
    try { const response=await resumeQoinBacktestJob(jobId); setJobState(response.status); }
    catch(error) { setStatus(error instanceof Error?error.message:"Could not resume replay."); }
  };
  const stopReplay = async () => {
    if (!jobId) return;
    try { const response=await stopQoinBacktestJob(jobId); setJobState(response.status); }
    catch(error) { setStatus(error instanceof Error?error.message:"Could not stop replay."); }
  };
  const run=async()=>{
    if (!authenticated) { onRequireAuth(); return; }
    setBusy(true);setStatus("");setResult(null);setJobId(null);setJobState("queued");setJobProgress(0);setJobTotal(0);
    try {
      const fromMs=from?Date.parse(from):undefined; const toMs=to?Date.parse(to):undefined;
      const initialCapital=Number(capital); const feeBps=Number(fee); const slippageBps=Number(slippage); const latencyMs=Number(latency); const participationRate=Number(participation); const impactBps=Number(impact);
      if(from && !Number.isFinite(fromMs)) throw new Error("Invalid start date");
      if(to && !Number.isFinite(toMs)) throw new Error("Invalid end date");
      if(fromMs !== undefined && toMs !== undefined && fromMs > toMs) throw new Error("Start date must be before or equal to end date.");
      if(!Number.isFinite(initialCapital) || initialCapital <= 0) throw new Error("Starting capital must be a finite amount greater than zero.");
      if(!Number.isFinite(feeBps) || feeBps < 0) throw new Error("Fee must be a finite, non-negative number of basis points.");
      if(!Number.isFinite(slippageBps) || slippageBps < 0) throw new Error("Slippage must be a finite, non-negative number of basis points.");
      if(!Number.isInteger(latencyMs) || latencyMs < 0 || latencyMs > 60000) throw new Error("Latency must be a whole number between 0 and 60000 milliseconds.");
      if(!Number.isFinite(participationRate) || participationRate <= 0 || participationRate > 1) throw new Error("Maximum liquidity participation must be greater than 0 and no more than 1.");
      if(!Number.isFinite(impactBps) || impactBps < 0 || impactBps > 1000 || slippageBps + impactBps >= 10000) throw new Error("Market impact must be 0–1000 bps and combined slippage/impact must stay below 10000 bps.");
      const started=await startQoinBacktestJob({symbol,venue,algorithm_id:algorithmId,algorithm_version:algorithmVersion,from_ts_ms:fromMs,to_ts_ms:toMs,
        initial_capital:initialCapital,fee_bps:feeBps,slippage_bps:slippageBps,latency_ms:latencyMs,max_participation_rate:participationRate,market_impact_bps:impactBps,limit:10000,historical_only:dataSource==="historical"});
      setJobId(started.job_id);setJobState(started.status);
      let output: QoinBacktestResult | null = null;
      while (true) {
        await new Promise(resolve=>window.setTimeout(resolve,750));
        const current=await getQoinBacktestJob(started.job_id);
        setJobState(current.status);setJobProgress(current.progress);setJobTotal(current.total);
        if (current.status==="completed" && current.result) { output=current.result; break; }
        if (["stopped","failed","interrupted"].includes(current.status)) {
          throw new Error(current.error || (current.status==="stopped"?"Replay stopped.":current.status==="interrupted"?"Replay was interrupted by a server restart.":"Replay failed."));
        }
      }
      if (!output) throw new Error("Replay completed without a result payload.");
      setResult(output);
      setMechanicsOpen(Boolean(output.last_decision));
      if (onPersistResearch) {
        const manifest = {
          dataset:{symbol,venue,from_ts_ms:output.from_ts_ms,to_ts_ms:output.to_ts_ms},
          algorithm:{id:algorithmId,version:algorithmVersion,name:algorithmName},
          execution:{initial_capital:initialCapital,fee_bps:feeBps,slippage_bps:slippageBps,
            latency_ms:latencyMs,max_participation_rate:participationRate,market_impact_bps:impactBps},
          evaluation_mode:dataSource==="historical"?"single_historical_replay":"single_captured_live_replay",data_source:dataSource,engine:"qoin-rust-axum-authoritative",
          source:"qoin-web-backtest-panel"
        };
        await onPersistResearch(manifest,{status:"completed",backtest:output});
        setStatus("Replay completed and saved to your Archive.");
      } else {
        setStatus("Replay completed from persisted events. Sign in to save it to Archive.");
      }
    } catch(error) {
      setStatus(error instanceof Error ? error.message : "Backtest failed");
    } finally {
      setBusy(false);
    }
  };
  const runWalkForward=async()=>{
    if (!authenticated) { onRequireAuth(); return; }
    setWalkForwardBusy(true);setWalkForwardStatus("");setWalkForwardResult(null);
    try {
      const fromMs=from?Date.parse(from):(dataSource==="historical"?coverage?.first_event_ts_ms:coverage?.live_first_event_ts_ms)??undefined;
      const toMs=to?Date.parse(to):(dataSource==="historical"?coverage?.last_event_ts_ms:coverage?.live_last_event_ts_ms)??undefined;
      const train=Number(trainDays),test=Number(testDays),step=Number(stepDays);
      if(fromMs==null||toMs==null||!Number.isFinite(fromMs)||!Number.isFinite(toMs)||fromMs<=0||toMs<=fromMs) throw new Error("Select a valid market-data range or wait for source coverage dates.");
      if(!Number.isInteger(train)||train<1||!Number.isInteger(test)||test<1||!Number.isInteger(step)||step<test) throw new Error("Train/test windows must be positive whole days and step must be at least the test window to avoid overlapping OOS folds.");
      const output=await runQoinWalkForwardBacktest({
        symbol,venue,from_ts_ms:fromMs,to_ts_ms:toMs,train_days:train,test_days:test,step_days:step,
        initial_capital:Number(capital),fee_bps:Number(fee),slippage_bps:Number(slippage),latency_ms:Number(latency),
        max_participation_rate:Number(participation),market_impact_bps:Number(impact),
        algorithm_id:algorithmId,algorithm_version:algorithmVersion,limit:250000,
        multiple_testing_trials:1,purge_ms:86400000,embargo_ms:86400000,
        historical_only:dataSource==="historical"
      });
      setWalkForwardResult(output);
      if (onPersistResearch) {
        const manifest = {
          dataset:{symbol,venue,from_ts_ms:fromMs,to_ts_ms:toMs},
          algorithm:{id:algorithmId,version:algorithmVersion,name:algorithmName},data_source:dataSource,
          execution:{initial_capital:Number(capital),fee_bps:Number(fee),slippage_bps:Number(slippage),
            latency_ms:Number(latency),max_participation_rate:Number(participation),market_impact_bps:Number(impact)},
          walk_forward:{train_days:train,test_days:test,step_days:step,purge_ms:86400000,embargo_ms:86400000},
          engine:"qoin-rust-axum-authoritative",source:"qoin-web-backtest-panel"
        };
        await onPersistResearch(manifest,{status:"completed",walk_forward:output});
        setWalkForwardStatus("Chronological out-of-sample evaluation completed and saved to your Archive.");
      } else {
        setWalkForwardStatus("Chronological out-of-sample evaluation completed. Sign in to save it to Archive.");
      }
    } catch(error) {
      setWalkForwardStatus(error instanceof Error?error.message:"Walk-forward evaluation failed");
    } finally { setWalkForwardBusy(false); }
  };
  const runPortfolioResearch=async()=>{
    if (!authenticated) { onRequireAuth(); return; }
    if(!result){setPortfolioStatus("Run a historical replay first.");return;}
    if(!result.equity_curve.length){setPortfolioStatus("This replay has no timestamped equity observations to value.");return;}
    setPortfolioBusy(true);setPortfolioStatus("");setPortfolioResult(null);
    try {
      const multiplier=1.0;
      if(!quoteCurrency.trim()) throw new Error("This instrument has no configured quote currency.");
      const events=[
        {kind:"deposit" as const,ts_ms:Math.max(1,result.from_ts_ms),currency:quoteCurrency.toUpperCase(),amount:result.initial_capital},
        ...result.fills.filter(fill=>fill.quantity>0&&(fill.action==="BUY"||fill.action==="SELL")).map(fill=>({
          kind:"trade" as const,ts_ms:fill.ts_ms,instrument_id:symbol,
          quantity_delta:fill.action==="BUY"?fill.quantity:-fill.quantity,
          price:fill.price,fee:fill.fee,fee_currency:quoteCurrency.toUpperCase()
        })),
        ...(result.net_funding_cashflow!==0?[{kind:"funding" as const,ts_ms:result.to_ts_ms,instrument_id:symbol,amount:result.net_funding_cashflow,currency:quoteCurrency.toUpperCase()}]:[])
      ].sort((a,b)=>a.ts_ms-b.ts_ms);
      const output=await runQoinPortfolioResearch({
        base_currency:quoteCurrency.toUpperCase(),
        instruments:[{instrument_id:symbol,asset_class:assetClass.toLowerCase(),quote_currency:quoteCurrency.toUpperCase(),contract_multiplier:multiplier}],
        events,fx_rates:[],correlations:[],
        marks:result.equity_curve.map(point=>({ts_ms:point.ts_ms,instrument_id:symbol,price:point.mark_price})),
        equity_curve:result.equity_curve.map(point=>({ts_ms:point.ts_ms,equity_base:point.equity,regime:null})),
        risk_limits:{
          max_instrument_exposure_pct:25,max_asset_class_exposure_pct:60,
          max_correlated_cluster_exposure_pct:40,max_drawdown_pct:20,
          max_gross_leverage:1,max_single_trade_pct:10
        }
      });
      setPortfolioResult(output);
      setPortfolioStatus("Portfolio ledger and risk report completed in the Rust research engine.");
    } catch(error) {
      setPortfolioStatus(error instanceof Error?error.message:"Portfolio research failed");
    } finally { setPortfolioBusy(false); }
  };
  const equityPoints=result?.equity_curve??[];
  const equityValues=equityPoints.map(point=>point.equity).filter(Number.isFinite);
  const equityMin=Math.min(...equityValues,0), equityMax=Math.max(...equityValues,1);
  const equitySpan=Math.max(1e-9,equityMax-equityMin);
  const equityPolyline=equityPoints.map((point,index)=>{
    const x=equityPoints.length<=1?0:index/(equityPoints.length-1)*800;
    const y=150-(point.equity-equityMin)/equitySpan*132;
    return x.toFixed(2)+","+y.toFixed(2);
  }).join(" ");
  return <section className="backtest-panel">
    <div className="attention-heading"><strong>Market event replay</strong><span>{algorithmName} · paper simulation</span></div>
    <p className="disclaimer">Replay uses immutable MongoDB market events. Captured live events are available as a separate source; missing observations are never fabricated.</p>
    <p className="disclaimer">Replay runs as an authenticated MongoDB-backed job. Pause and Stop are checked between market events; completed results and progress are persisted with the job record. A server restart marks an unfinished job interrupted rather than presenting it as completed.</p>
    {venue === "exness" ? <p className="disclaimer">Exness replay uses persisted historical quote/tick events for {symbol}. Live quotes are never substituted for missing history. Quote-only records without bid/ask size support signal replay but do not create fabricated execution fills.</p> : null}
    <div className="backtest-data-coverage" role="status">
      <strong>Stored market data coverage</strong>
      {coverage ? <span>{coverage.historical_event_count.toLocaleString()} historical · {coverage.live_event_count.toLocaleString()} captured live events · historical {coverage.first_event_ts_ms ? new Date(coverage.first_event_ts_ms).toLocaleString() : "—"} → {coverage.last_event_ts_ms ? new Date(coverage.last_event_ts_ms).toLocaleString() : "—"} · live {coverage.live_first_event_ts_ms ? new Date(coverage.live_first_event_ts_ms).toLocaleString() : "—"} → {coverage.live_last_event_ts_ms ? new Date(coverage.live_last_event_ts_ms).toLocaleString() : "—"} · {Object.entries(coverage.event_type_counts).map(([kind,count])=>kind+" "+count.toLocaleString()).join(" · ")}</span> : <span>{coverageError || "Checking stored market data…"}</span>}
    </div>
    <div className="backtest-data-coverage" role="status">
      <strong>Imported historical dataset integrity</strong>
      {datasetManifests.length>0 ? datasetManifests.map(manifest=><span key={manifest.dataset_version}>
        {manifest.quality_status} · {manifest.event_count.toLocaleString()} observed events · {manifest.invalid_event_count.toLocaleString()} invalid · max gap {manifest.max_observed_gap_ms == null ? "unknown" : (manifest.max_observed_gap_ms/1000).toFixed(1)+"s"} · {manifest.gap_count.toLocaleString()} gaps · {manifest.dataset_version}
      </span>) : <span>{manifestError || "No immutable dataset manifest exists for this symbol and venue yet."}</span>}
      <span>Coverage describes observed source events only; it does not certify that a provider supplied every market event.</span>
    </div>
    <section className="backtest-state-paced">
      <div className="attention-heading"><strong>State-paced engine · Mongo historical replay</strong><span>Shared 7-force engine · decision-only</span></div>
      <p className="disclaimer">Runs the production state-paced engine directly over the selected provider's historical MongoDB events: five-minute windows, a bounded twelve-window memory ring, exponential decay and the configured learning-only period. This is not a synthetic fixture or a broker execution simulation.</p>
      <div className="backtest-controls">
        <label>Historical provider <input value={statePacedProvider} onChange={event=>setStatePacedProvider(event.target.value)} placeholder="Exact stored provider ID" /></label>
        <label>Dataset ID (optional) <input value={statePacedDatasetId} onChange={event=>setStatePacedDatasetId(event.target.value)} placeholder="Exact immutable dataset ID" /></label>
        <label>Observation mode <select value={statePacedMode} onChange={event=>setStatePacedMode(event.target.value as "trade_level"|"proxy")}><option value="trade_level">Trade-level (observed size + aggressor side)</option><option value="proxy">Quote / proxy observations</option></select></label>
        <button className="primary-button" onClick={()=>void runStatePaced()} disabled={statePacedBusy||!authenticated||!coverage||coverage.historical_event_count===0}>{statePacedBusy?"Running state-paced replay…":"Run state-paced Mongo replay"}</button>
      </div>
      {statePacedStatus?<p className="disclaimer" role="status">{statePacedStatus}</p>:null}
      {statePacedResult?<>
        <div className="backtest-metrics">
          <div><span>Historical events</span><strong>{statePacedResult.events_processed.toLocaleString()}</strong></div>
          <div><span>Windows processed</span><strong>{statePacedResult.windows_processed.toLocaleString()}</strong></div>
          <div><span>Valid memory windows</span><strong>{statePacedResult.valid_windows.toLocaleString()}</strong></div>
          <div><span>BUY / SELL / WAIT</span><strong>{String(statePacedResult.run.aggregate_metrics.buy_count??0)} / {String(statePacedResult.run.aggregate_metrics.sell_count??0)} / {String(statePacedResult.run.aggregate_metrics.wait_count??0)}</strong></div>
          <div><span>Model</span><strong>{statePacedResult.run.model_version}</strong></div>
          <div><span>Dataset fingerprint</span><strong>{statePacedResult.run.dataset_hash.slice(0,16)}…</strong></div>
        </div>
        <div className="trace-table-wrap"><table className="trace-table"><thead><tr><th>Decision time</th><th>Window</th><th>Valid windows</th><th>Action</th><th>Score</th><th>Reason</th></tr></thead><tbody>
          {statePacedResult.decisions.slice(-100).map((decision,index)=><tr key={decision.decision_at_ms+"-"+index}><td>{new Date(decision.decision_at_ms).toLocaleString()}</td><td>{new Date(decision.window_start_ms).toLocaleTimeString()} – {new Date(decision.window_end_ms).toLocaleTimeString()}</td><td>{decision.valid_windows}</td><td>{decision.action.toUpperCase()}</td><td>{decision.score==null?"—":decision.score.toFixed(5)}</td><td>{decision.reason||"—"}</td></tr>)}
        </tbody></table></div>
        <p className="disclaimer">Run {statePacedResult.run.run_id} · {statePacedResult.run.data_mode} · {new Date(statePacedResult.run.range_start_ms).toLocaleString()} → {new Date(statePacedResult.run.range_end_ms).toLocaleString()} · execution_mode: decisions_only.</p>
      </>:null}
    </section>
    <div className="backtest-controls">
      <label>Data source <select value={dataSource} onChange={event=>setDataSource(event.target.value as "historical"|"live")}><option value="historical">Imported historical data</option><option value="live">Captured live stream</option></select></label>
      <label>From <input type="datetime-local" value={from} onChange={e=>setFrom(e.target.value)} /></label>
      <label>To <input type="datetime-local" value={to} onChange={e=>setTo(e.target.value)} /></label>
      <label>Starting capital <input type="number" min="0.01" step="any" value={capital} onChange={e=>setCapital(e.target.value)} /></label>
      <label>Fee (bps) <input type="number" min="0" step="any" value={fee} onChange={e=>setFee(e.target.value)} /></label>
      <label>Slippage (bps) <input type="number" min="0" step="any" value={slippage} onChange={e=>setSlippage(e.target.value)} /></label>
      <label>Latency (ms) <input type="number" min="0" max="60000" step="1" value={latency} onChange={e=>setLatency(e.target.value)} /></label>
      <label>Max liquidity participation (0–1) <input type="number" min="0.001" max="1" step="0.01" value={participation} onChange={e=>setParticipation(e.target.value)} /></label>
      <label>Market impact (bps) <input type="number" min="0" max="1000" step="any" value={impact} onChange={e=>setImpact(e.target.value)} /></label>
      {authenticated ? <div className="coverage-actions">
        <button className="primary-button" onClick={()=>void run()} disabled={busy || (dataSource==="historical" ? coverage?.historical_event_count === 0 : coverage?.live_event_count === 0)}>Start replay</button>
        {busy && jobState==="running" ? <button className="secondary-button" onClick={()=>void pauseReplay()}>Pause</button> : null}
        {busy && jobState==="paused" ? <button className="secondary-button" onClick={()=>void resumeReplay()}>Resume</button> : null}
        {busy ? <button className="secondary-button" onClick={()=>void stopReplay()}>Stop</button> : null}
        {busy ? <span className="disclaimer">{jobState} · {jobProgress.toLocaleString()} / {jobTotal.toLocaleString()} events</span> : null}
      </div> : <div className="empty-state"><p>Sign in before starting a backtest or walk-forward evaluation.</p><button className="primary-button" onClick={onRequireAuth}>Sign in</button></div>}
      <div className="backtest-walk-forward-controls">
        <label>Train window (days) <input type="number" min="1" max="3650" step="1" value={trainDays} onChange={e=>setTrainDays(e.target.value)} /></label>
        <label>Test window (days) <input type="number" min="1" max="365" step="1" value={testDays} onChange={e=>setTestDays(e.target.value)} /></label>
        <label>Step (days) <input type="number" min="1" max="365" step="1" value={stepDays} onChange={e=>setStepDays(e.target.value)} /></label>
        <button onClick={()=>authenticated ? void runWalkForward() : onRequireAuth()} disabled={!authenticated || walkForwardBusy || (dataSource==="historical" ? coverage?.historical_event_count === 0 : coverage?.live_event_count === 0)}>{walkForwardBusy?"Evaluating…":"Run walk-forward"}</button>
      </div>
      {walkForwardStatus ? <p className="disclaimer" role="status">{walkForwardStatus}</p> : null}
      {walkForwardResult ? <section className="backtest-walk-forward-results" aria-label="Walk-forward results">
        <div className="attention-heading"><strong>Out-of-sample results</strong><span>{walkForwardResult.out_of_sample_summary.completed_test_folds} completed folds</span></div>
        <p className="disclaimer">Replay input {walkForwardResult.replay_dataset_version} · {walkForwardResult.algorithm_id}@{walkForwardResult.algorithm_version} · {walkForwardResult.dataset_event_count.toLocaleString()} market events</p>
        <div className="backtest-metrics">
          <div><span>Mean test return</span><strong>{walkForwardResult.out_of_sample_summary.mean_net_return_pct == null ? "—" : walkForwardResult.out_of_sample_summary.mean_net_return_pct.toFixed(3)+"%"}</strong></div>
          <div><span>Mean Sharpe</span><strong>{walkForwardResult.out_of_sample_summary.mean_sharpe_ratio == null ? "—" : walkForwardResult.out_of_sample_summary.mean_sharpe_ratio.toFixed(3)}</strong></div>
          <div><span>Mean Sortino</span><strong>{walkForwardResult.out_of_sample_summary.mean_sortino_ratio == null ? "—" : walkForwardResult.out_of_sample_summary.mean_sortino_ratio.toFixed(3)}</strong></div>
          <div><span>Worst fold drawdown</span><strong>{walkForwardResult.out_of_sample_summary.max_test_drawdown_pct.toFixed(3)}%</strong></div>
          <div><span>Test events</span><strong>{walkForwardResult.out_of_sample_summary.test_event_count.toLocaleString()}</strong></div>
          <div><span>Exit orders</span><strong>{walkForwardResult.out_of_sample_summary.exit_orders.toLocaleString()}</strong></div>
        </div>
        <div className="trace-table-wrap"><table className="trace-table"><thead><tr><th>Fold</th><th>Test period</th><th>Events</th><th>Net return</th><th>Drawdown</th><th>Trades</th><th>Win rate</th><th>Profit factor</th><th>Sharpe</th><th>Sortino</th></tr></thead>
          <tbody>{walkForwardResult.folds.map(fold=><tr key={fold.fold}><td>{fold.fold}</td><td>{fold.window ? new Date(fold.window.test_start_ms).toLocaleDateString()+" – "+new Date(fold.window.test_end_ms).toLocaleDateString() : "—"}</td><td>{fold.test_event_count ?? "—"}</td><td>{fold.out_of_sample ? fold.out_of_sample.net_return_pct.toFixed(3)+"%" : "—"}</td><td>{fold.out_of_sample ? fold.out_of_sample.max_drawdown_pct.toFixed(3)+"%" : "—"}</td><td>{fold.out_of_sample?.trade_count ?? "—"}</td><td>{fold.out_of_sample?.win_rate_pct == null ? "—" : fold.out_of_sample.win_rate_pct.toFixed(2)+"%"}</td><td>{fold.out_of_sample?.profit_factor == null ? "—" : fold.out_of_sample.profit_factor.toFixed(3)}</td><td>{fold.out_of_sample?.sharpe_ratio == null ? "—" : fold.out_of_sample.sharpe_ratio.toFixed(3)}</td><td>{fold.out_of_sample?.sortino_ratio == null ? "—" : fold.out_of_sample.sortino_ratio.toFixed(3)}</td></tr>)}</tbody></table></div>
        <ul>{walkForwardResult.limitations.map(item=><li key={item}>{item}</li>)}</ul>
      </section> : null}

    </div>
    {status && <p className="disclaimer" role="status">{status}</p>}
    {result && <>
      {result.last_decision ? <div className="backtest-last-decision">
        <div><span>LAST REPLAYED ENGINE DECISION</span><strong>{result.last_decision.action.toUpperCase()} · {result.last_decision.score == null ? "score unavailable" : result.last_decision.score.toFixed(4)}</strong></div>
      </div> : null}
      <div className="backtest-metrics">
        <div><span>Net P/L</span><strong>{result.net_pnl.toFixed(2)}</strong></div>
        <div><span>Net return</span><strong>{result.net_return_pct.toFixed(3)}%</strong></div>
        <div><span>Max drawdown</span><strong>{result.max_drawdown_pct.toFixed(3)}%</strong></div>
        <div><span>Final equity</span><strong>{result.final_equity.toFixed(2)}</strong></div>
        <div><span>Events / decisions</span><strong>{result.events_replayed} / {result.decisions}</strong></div>
        <div><span>Largest raw-event gap</span><strong>{(result.max_event_gap_ms / 1000).toFixed(1)}s</strong></div>
        <div><span>Gaps over 5 minutes</span><strong>{result.event_gaps_over_5m}</strong></div>
        <div><span>Annualized return</span><strong>{result.annualized_return_pct == null ? "—" : result.annualized_return_pct.toFixed(3)+"%"}</strong></div>
        <div><span>Annualized volatility</span><strong>{result.annualized_volatility_pct == null ? "—" : result.annualized_volatility_pct.toFixed(3)+"%"}</strong></div>
        <div><span>Sharpe (annualized)</span><strong>{result.sharpe_ratio == null ? "—" : result.sharpe_ratio.toFixed(3)}</strong></div>
        <div><span>Sortino (annualized)</span><strong>{result.sortino_ratio == null ? "—" : result.sortino_ratio.toFixed(3)}</strong></div>
        <div><span>Calmar</span><strong>{result.calmar_ratio == null ? "—" : result.calmar_ratio.toFixed(3)}</strong></div>
        <div><span>Exit orders</span><strong>{result.trade_count}</strong></div>
        <div><span>Win rate</span><strong>{result.win_rate_pct == null ? "—" : result.win_rate_pct.toFixed(2)+"%"}</strong></div>
        <div><span>Profit factor</span><strong>{result.profit_factor == null ? "—" : result.profit_factor.toFixed(3)}</strong></div>
        <div><span>Expectancy / exit</span><strong>{result.expectancy_per_exit_order == null ? "—" : result.expectancy_per_exit_order.toFixed(4)}</strong></div>
        <div><span>Turnover (quote)</span><strong>{result.turnover_quote.toFixed(2)}</strong></div>
        <div><span>Average exposure</span><strong>{result.average_exposure_pct == null ? "—" : result.average_exposure_pct.toFixed(2)+"%"}</strong></div>
        <div><span>Max drawdown recovery</span><strong>{result.max_drawdown_recovery_hours == null ? "—" : result.max_drawdown_recovery_hours.toFixed(2)+"h"}</strong></div>
        <div><span>BUY / SELL / WAIT</span><strong>{result.buy_decisions} / {result.sell_decisions} / {result.wait_decisions}</strong></div>
        <div><span>Fees paid</span><strong>{result.fees_paid.toFixed(4)}</strong></div>
        <div><span>Slippage cost</span><strong>{result.slippage_paid.toFixed(4)}</strong></div>
        <div><span>Submission latency</span><strong>{result.latency_ms} ms</strong></div>
        <div><span>Max liquidity participation</span><strong>{(result.max_participation_rate * 100).toFixed(1)}%</strong></div>
        <div><span>Impact coefficient</span><strong>{result.market_impact_bps.toFixed(2)} bps</strong></div>
        <div><span>Market impact cost</span><strong>{result.market_impact_paid.toFixed(4)}</strong></div>
        <div><span>Net funding (received +)</span><strong>{result.net_funding_cashflow.toFixed(4)}</strong></div>
        <div><span>Funding settlements</span><strong>{result.funding_settlements}</strong></div>
      </div>
      <section className="backtest-equity-curve" aria-label="Mark-to-market equity curve">
        <div className="attention-heading"><strong>Equity curve</strong><span>{equityPoints.length.toLocaleString()} sampled observations</span></div>
        {equityPoints.length>1 ? <svg viewBox="0 0 800 170" role="img" aria-label="Timestamped mark-to-market equity curve" preserveAspectRatio="none">
          <line x1="0" y1="150" x2="800" y2="150" stroke="currentColor" opacity=".18" />
          <polyline points={equityPolyline} fill="none" stroke="#2563EB" strokeWidth="2" vectorEffect="non-scaling-stroke" />
        </svg> : <p className="disclaimer">Not enough timestamped marks to draw an equity curve.</p>}
      </section>
      {result.reproducibility ? <p className="disclaimer">Replay input {result.reproducibility.replay_dataset_version} · {result.reproducibility.algorithm_id}@{result.reproducibility.algorithm_version} · {result.reproducibility.event_count.toLocaleString()} events · historical-only: {String(result.reproducibility.historical_only)}</p> : null}
      <section className="backtest-portfolio-report" aria-label="Portfolio risk report">
        <div className="attention-heading"><strong>Portfolio risk report</strong><span>{assetClass} · base {quoteCurrency||"unconfigured"}</span></div>
        <p className="disclaimer">Single-instrument report using the replay engine's current unit-notional accounting (contract multiplier 1.0) and the instrument's quote currency as base. It does not infer broker contract sizes or FX conversions.</p>
        <button onClick={runPortfolioResearch} disabled={portfolioBusy||!result}>{portfolioBusy?"Calculating…":"Run portfolio risk report"}</button>
        {portfolioStatus ? <p className="disclaimer" role="status">{portfolioStatus}</p> : null}
        {portfolioResult ? <>
          <div className="backtest-metrics">
            <div><span>Portfolio return</span><strong>{portfolioResult.metrics.total_return_pct.toFixed(3)}%</strong></div>
            <div><span>Annualized volatility</span><strong>{portfolioResult.metrics.annualized_volatility_pct==null?"—":portfolioResult.metrics.annualized_volatility_pct.toFixed(3)+"%"}</strong></div>
            <div><span>Portfolio Sharpe</span><strong>{portfolioResult.metrics.sharpe_ratio==null?"—":portfolioResult.metrics.sharpe_ratio.toFixed(3)}</strong></div>
            <div><span>Portfolio Sortino</span><strong>{portfolioResult.metrics.sortino_ratio==null?"—":portfolioResult.metrics.sortino_ratio.toFixed(3)}</strong></div>
            <div><span>Portfolio Calmar</span><strong>{portfolioResult.metrics.calmar_ratio==null?"—":portfolioResult.metrics.calmar_ratio.toFixed(3)}</strong></div>
            <div><span>Portfolio drawdown</span><strong>{portfolioResult.metrics.max_drawdown_pct.toFixed(3)}%</strong></div>
            <div><span>Turnover</span><strong>{portfolioResult.metrics.turnover_pct.toFixed(3)}%</strong></div>
            <div><span>Observations</span><strong>{portfolioResult.metrics.observations.toLocaleString()}</strong></div>
            <div><span>Average holding</span><strong>{portfolioResult.metrics.average_holding_hours==null?"—":portfolioResult.metrics.average_holding_hours.toFixed(2)+"h"}</strong></div>
            <div><span>Gross exposure</span><strong>{portfolioResult.gross_exposure_base.toFixed(2)} {portfolioResult.base_currency}</strong></div>
            <div><span>Net exposure</span><strong>{portfolioResult.net_exposure_base.toFixed(2)} {portfolioResult.base_currency}</strong></div>
          </div>
          {portfolioResult.risk_violations.length>0 ? <ul>{portfolioResult.risk_violations.map((violation,index)=><li key={violation.code+violation.subject+index}>{violation.code}: {violation.subject} — {violation.observed.toFixed(2)} exceeds {violation.limit.toFixed(2)}</li>)}</ul> : <p className="disclaimer">No configured portfolio risk limits were breached in this report.</p>}
          <p className="disclaimer">Portfolio run {portfolioResult.run_fingerprint} · {portfolioResult.assumptions.join(" · ")}</p>
        </> : null}
      </section>
      <p className="disclaimer">Strategy {result.strategy_key}@{result.strategy_version} · {result.venue} · {new Date(result.from_ts_ms).toLocaleString()} → {new Date(result.to_ts_ms).toLocaleString()}</p>
      <h4>Execution cost stress (cost-only; fills not recomputed)</h4>
      <div className="trace-table-wrap"><table className="trace-table"><thead><tr><th>Scenario</th><th>Cost multiplier</th><th>Fees</th><th>Slippage</th><th>Market impact</th><th>Estimated net P/L</th><th>Estimated return</th></tr></thead>
      <tbody>{result.execution_stress_scenarios.map(scenario=><tr key={scenario.name}><td>{scenario.name}</td><td>{scenario.cost_multiplier.toFixed(1)}×</td><td>{scenario.fees_paid.toFixed(4)}</td><td>{scenario.slippage_paid.toFixed(4)}</td><td>{scenario.market_impact_paid.toFixed(4)}</td><td>{scenario.estimated_net_pnl.toFixed(4)}</td><td>{scenario.estimated_return_pct.toFixed(3)}%</td></tr>)}</tbody></table></div>
      <div className="trace-table-wrap"><table className="trace-table"><thead><tr><th>Order</th><th>Decision / submission / fill</th><th>Action</th><th>Price</th><th>This fill / cumulative / target / remaining</th><th>Fee</th><th>Slippage</th><th>Impact (bps / cost)</th><th>Realized P/L</th><th>Equity</th><th>Reason</th></tr></thead>
      <tbody>{result.fills.map((fill,index)=><tr key={fill.order_id+"-"+fill.event_id+"-"+index}><td>{fill.order_id} · {fill.status}</td><td>{new Date(fill.decision_ts_ms).toLocaleTimeString()} / {new Date(fill.submitted_ts_ms).toLocaleTimeString()} / {new Date(fill.ts_ms).toLocaleTimeString()}</td><td>{fill.action}</td><td>{fill.price.toPrecision(8)}</td><td>{fill.quantity.toPrecision(6)} / {fill.filled_quantity.toPrecision(6)} / {fill.target_quantity.toPrecision(6)} / {fill.remaining_quantity.toPrecision(6)}</td><td>{fill.fee.toFixed(4)}</td><td>{fill.slippage_cost.toFixed(4)}</td><td>{fill.market_impact_bps.toFixed(3)} / {fill.market_impact_cost.toFixed(4)}</td><td>{fill.realized_pnl.toFixed(4)}</td><td>{fill.equity_after.toFixed(4)}</td><td>{fill.reason}</td></tr>)}</tbody></table></div>
      {result.unfilled_pending_order && <p className="disclaimer">Unfilled {result.unfilled_pending_order.status} {result.unfilled_pending_order.action.toUpperCase()} order {result.unfilled_pending_order.order_id} · filled {result.unfilled_pending_order.filled_quantity.toPrecision(6)} / {result.unfilled_pending_order.target_quantity?.toPrecision(6) ?? "not sized"} · remaining {result.unfilled_pending_order.remaining_quantity?.toPrecision(6) ?? "not sized"} · submitted {new Date(result.unfilled_pending_order.submitted_ts_ms).toLocaleString()}.</p>}
      <details className="trace-details"><summary>Replay assumptions and full result</summary><ul>{result.assumptions.map((item,index)=><li key={index}>{item}</li>)}</ul><pre>{JSON.stringify(result,null,2)}</pre></details>
    </>}
    {mechanicsOpen && result?.last_decision ? <div className="backtest-mechanics-overlay" role="presentation" onMouseDown={event=>{if(event.target===event.currentTarget)setMechanicsOpen(false)}}>
      <div className="backtest-mechanics-dialog" role="dialog" aria-modal="true" aria-label="Historical replay mechanics" onMouseDown={event=>event.stopPropagation()}>
        <MechanicsScreen
          decision={{
            symbol,
            ...(result.last_decision.engine_mechanics ?? {}),
            action: result.last_decision.action,
            decision: result.last_decision.action as QoinVectorDecision["decision"],
            score: result.last_decision.score ?? undefined,
            alignment: result.last_decision.alignment ?? undefined,
            angle_radians: result.last_decision.angle_radians ?? undefined,
            feature_trace: result.last_decision.feature_trace ?? [],
          } as QoinVectorDecision}
          marketState={null}
          streamStatus="Historical replay · persisted events"
          replayFrames={(result.frames ?? []) as QoinReplayFrame[]}
          historicalReplay
          symbol={symbol}
          instrumentId={symbol}
          market={assetClass}
          name={symbol}
          onBack={()=>setMechanicsOpen(false)}
        />
      </div>
    </div> : null}
  </section>;
}

function InstrumentCard({ item, onOpen, live, onDiscuss, social, onLike, sector, archiveFeatures = false, algorithmId = "qoin-vector-baseline", algorithmVersion = "edge-map-v1", algorithmName = algorithmId, authenticated = false, onRequireAuth = () => {}, onPersistResearch, mode = "live", onSwitchMode }: { item: Instrument; onOpen: () => void; live?: { state?: QoinMarketState; decision?: QoinVectorDecision; event?: QoinStreamUpdate["event"] }; onDiscuss?: () => void; social?: ExploreSocialState; onLike?: () => void; sector?: string; archiveFeatures?: boolean; algorithmId?: string; algorithmVersion?: string; algorithmName?: string; authenticated?: boolean; onRequireAuth?: () => void; onPersistResearch?: (manifest: Record<string, unknown>, result: Record<string, unknown>) => Promise<void>; mode?: InstrumentMode; onSwitchMode?: (mode: InstrumentMode) => void }) {
  const price = live?.state?.last_price;
  const action = live?.decision?.action;
  const [showArchiveChart, setShowArchiveChart] = useState(false);
  const archiveViewportRef = useRef<HTMLDivElement | null>(null);
  const [activeArchiveFace, setActiveArchiveFace] = useState(0);
  useEffect(() => {
    const viewport = archiveViewportRef.current;
    const activeFace = viewport?.children[activeArchiveFace] as HTMLElement | undefined;
    if (viewport && activeFace) viewport.style.height = `${activeFace.scrollHeight}px`;
  }, [activeArchiveFace, showArchiveChart]);
  const [archiveCommentDraft, setArchiveCommentDraft] = useState("");
  const [archiveMockComment, setArchiveMockComment] = useState<{ author: string; body: string } | null>(null);
  const [archiveLocalLiked, setArchiveLocalLiked] = useState(false);

  if (!archiveFeatures) {
    const comments = social?.comments || [];
    const latestComment = comments[comments.length - 1];
    return <article className="instrument-card qoin-instrument-card explore-compact-card explore-social-card" onClick={onOpen} onKeyDown={(event) => { if (event.target === event.currentTarget && (event.key === "Enter" || event.key === " ")) { event.preventDefault(); onOpen(); } }}>
      <button className="card-main" type="button" onClick={(event) => { event.stopPropagation(); onOpen(); }} aria-label={`Open ${item.name}`}>
        <span className="asset-mark" >{item.symbol.slice(0, 1)}</span>
        <span className="asset-copy"><strong>{item.name}</strong><small>{item.symbol} · {sector || "Listed equity"}</small></span>
        <span className="open-arrow" aria-hidden="true">›</span>
      </button>
      {item.description ? <p className="explore-social-description">{item.description}</p> : null}
      {onDiscuss ? <button type="button" className="explore-comment-preview" onClick={(event) => { event.stopPropagation(); onDiscuss(); }}>
        {latestComment ? <><span className="explore-comment-author">{latestComment.author}</span><span className="explore-comment-body">{latestComment.body}</span></> : <span className="explore-comment-empty">No comments yet. Start the discussion.</span>}
      </button> : null}
      <div className="explore-social-actions">
        {onLike ? <button type="button" className={social?.liked ? "explore-social-like liked" : "explore-social-like"} aria-pressed={Boolean(social?.liked)} onClick={(event) => { event.stopPropagation(); onLike(); }}>{social?.liked ? "♥ Liked" : "♡ Like"} <span>{social?.likes ?? 0}</span></button> : null}
        {onDiscuss ? <button type="button" className="explore-social-comment" onClick={(event) => { event.stopPropagation(); onDiscuss(); }}>Comment <span>{comments.length}</span></button> : null}
      </div>
    </article>;
  }

  const brokers = [
    { name: "HFM", short: "HFM", status: "MT5 bridge · setup required" },
    { name: "XM", short: "XM", status: "MT5 bridge · setup required" },
    { name: "Exness", short: "EXNESS", status: "Native order API · release gated" },
    { name: "FXPesa", short: "FXPESA", status: "MT5 bridge · setup required" },
    { name: "FXTM", short: "FXTM", status: "MT5 bridge · setup required" },
  ];

  return <article
    className="instrument-card qoin-instrument-card archive-swipe-card"
    tabIndex={0}
    aria-label={`Open ${item.name} 3D vector mechanics`}
    onClick={(event) => {
      if ((event.target as HTMLElement).closest("button, input, textarea, select, a, [contenteditable='true']")) return;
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
    <div ref={archiveViewportRef} className="archive-card-face-viewport" aria-label={item.name + " research views"} onScroll={(event) => { const viewport = event.currentTarget; const page = Math.round(viewport.scrollLeft / Math.max(1, viewport.clientWidth)); setActiveArchiveFace(Math.min(2, Math.max(0, page))); if (page >= 1) setShowArchiveChart(true); }}>
      <div className="archive-card-face-track">
        <section className="archive-card-face archive-card-live-face" aria-label={item.name + " live view"}>
          <header className="archive-card-topline">
            <div className="archive-card-mode-switch" role="group" aria-label={item.name + " research mode"}>
              <button type="button" className={mode === "live" ? "active" : ""} aria-pressed={mode === "live"} onClick={(event) => { event.stopPropagation(); onSwitchMode?.("live"); }}>Live</button>
              <button type="button" className={mode === "backtest" ? "active" : ""} aria-pressed={mode === "backtest"} onClick={(event) => { event.stopPropagation(); onSwitchMode?.("backtest"); }}>Backtest</button>
            </div>
            <span className="archive-algorithm-label">{algorithmName} · {algorithmVersion}</span>
          </header>
          <div className="archive-instrument-header">
            <div className="archive-instrument-identity">
              <span className="asset-mark" >{item.symbol.slice(0, 1)}</span>
              <div className="asset-copy"><strong>{item.name}</strong><small>{item.symbol} <span>·</span> {item.market}</small></div>
            </div>
          </div>
          <section className="archive-market-summary" aria-label="Market snapshot">
            <div><span className="archive-data-label">LAST PRICE</span><strong>{price == null ? "—" : price.toLocaleString(undefined, { maximumFractionDigits: 8 })}</strong></div>
            <div><span className="archive-data-label">VECTOR ACTION</span><strong className={action ? "archive-action-value" : "archive-action-muted"}>{action ? action.toUpperCase() : "NO SIGNAL"}</strong></div>
            <div><span className="archive-data-label">MARKET</span><strong>{item.market}</strong></div>
          </section>
          {item.description ? <p className="archive-instrument-description">{item.description}</p> : null}
          <section className="archive-broker-section" aria-label={item.name + " broker directory"}>
            <div className="archive-broker-heading"><strong>Available connections</strong><span>5 PREVIEWED</span></div>
            <div className="archive-broker-list">{brokers.map(broker => <div className="archive-broker-item" key={broker.short}><strong>{broker.name}</strong><span>{broker.status}</span></div>)}</div>
          </section>
          <section className="archive-card-discussion" aria-label={item.name + " discussion preview"}>
            <div className="archive-discussion-heading"><strong>Community</strong><span>DISCUSSION PREVIEW</span></div>
            <div className="archive-mock-comment">
              <span className="archive-comment-avatar">M</span>
              <div><strong>{archiveMockComment?.author || social?.comments?.[social.comments.length - 1]?.author || "Maya K."}</strong><p>{archiveMockComment?.body || social?.comments?.[social.comments.length - 1]?.body || "Watching this setup closely. The latest vector shift is worth discussing."}</p></div>
            </div>
            <form className="archive-comment-composer" onSubmit={(event) => { event.preventDefault(); const body = archiveCommentDraft.trim(); if (!body) return; setArchiveMockComment({ author: "You", body }); setArchiveCommentDraft(""); }}>
              <input aria-label="Write a comment" value={archiveCommentDraft} onChange={(event) => setArchiveCommentDraft(event.target.value)} placeholder="Add to the discussion…" maxLength={240} />
              <button type="submit" className="archive-comment-send" aria-label="Send comment" title="Send comment" disabled={!archiveCommentDraft.trim()}><span aria-hidden="true">➤</span></button>
            </form>
            <div className="archive-card-social-footer">
              <button type="button" className={(social?.liked || archiveLocalLiked) ? "archive-like-button liked" : "archive-like-button"} aria-pressed={Boolean(social?.liked || archiveLocalLiked)} onClick={() => { if (onLike) onLike(); else setArchiveLocalLiked(value => !value); }}>
                <span aria-hidden="true">{(social?.liked || archiveLocalLiked) ? "♥" : "♡"}</span> {(social?.liked || archiveLocalLiked) ? "Liked" : "Like"} <b>{(social?.likes ?? 0) + (archiveLocalLiked && !social?.liked ? 1 : 0)}</b>
              </button>
              <span className="archive-comment-count">{(social?.comments?.length ?? 0) + (archiveMockComment ? 1 : 0)} comments</span>
            </div>
          </section>
        </section>
        <section className="archive-card-face archive-card-chart-face" aria-label={item.name + " full chart"}>
          <header className="archive-card-page-heading"><div><span>MARKET CHART</span><strong>{item.name} · {item.symbol}</strong></div><span>02 / 03</span></header>
          {showArchiveChart ? <div className="archive-chart-stage"><TradingChart symbol={item.engineSymbol} venue={item.engineVenue} market={item.market} name={item.name} /></div> : <div className="archive-chart-placeholder" aria-label="Swipe to load chart">Swipe to view chart</div>}
        </section>
        <section className="archive-card-face archive-card-backtest-face" aria-label={item.name + " backtesting"}>
          <header className="archive-card-page-heading"><div><span>HISTORICAL RESEARCH</span><strong>Backtesting · {item.symbol}</strong></div><span>03 / 03</span></header>
          <BacktestPanel symbol={item.engineSymbol} venue={item.engineVenue} provider={item.provider} assetClass={item.market} quoteCurrency={item.quoteCurrency||""} algorithmId={algorithmId} algorithmVersion={algorithmVersion} algorithmName={algorithmName} authenticated={authenticated} onRequireAuth={onRequireAuth} onPersistResearch={onPersistResearch} />
        </section>
      </div>
    </div>
  </article>;
}
const BROKER_DIRECTORY_PREVIEW = [
  { id:"binance_usdm", name:"Binance USD-M", category:"Crypto exchange", status:"adapter_pending", detail:"Server-side credentials and a conformance-tested Qoin adapter are required.", selectable:true },
  { id:"coinbase_advanced_trade", name:"Coinbase Advanced Trade", category:"Crypto exchange", status:"adapter_pending", detail:"Advanced Trade REST/WebSocket; Qoin adapter pending.", selectable:true },
  { id:"kraken_spot", name:"Kraken Spot", category:"Crypto exchange", status:"adapter_pending", detail:"Spot REST/WebSocket; Qoin adapter pending.", selectable:true },
  { id:"bybit", name:"Bybit", category:"Crypto exchange", status:"adapter_pending", detail:"V5 REST/WebSocket; Qoin adapter pending.", selectable:true },
  { id:"okx", name:"OKX", category:"Crypto exchange", status:"adapter_pending", detail:"REST/WebSocket; Qoin adapter pending.", selectable:true },
  { id:"bitget", name:"Bitget", category:"Crypto exchange", status:"adapter_pending", detail:"REST/WebSocket; Qoin adapter pending.", selectable:true },
  { id:"gate_io", name:"Gate.io", category:"Crypto exchange", status:"adapter_pending", detail:"REST/WebSocket; Qoin adapter pending.", selectable:true },
  { id:"kucoin", name:"KuCoin", category:"Crypto exchange", status:"adapter_pending", detail:"REST/WebSocket; Qoin adapter pending.", selectable:true },
  { id:"deribit", name:"Deribit", category:"Crypto exchange", status:"adapter_pending", detail:"Crypto derivatives API; Qoin adapter pending.", selectable:true },
  { id:"hyperliquid", name:"Hyperliquid", category:"Crypto exchange", status:"adapter_pending", detail:"Wallet authorization and exchange adapter pending.", selectable:true },
  { id:"oanda", name:"OANDA", category:"Forex broker", status:"adapter_pending", detail:"v20 REST/streaming; Qoin execution adapter pending.", selectable:true },
  { id:"ig", name:"IG", category:"Forex broker", status:"adapter_pending", detail:"REST/streaming API; account eligibility and adapter pending.", selectable:true },
  { id:"fxcm", name:"FXCM", category:"Forex broker", status:"adapter_pending", detail:"Trading API/ForexConnect; account eligibility and adapter pending.", selectable:true },
  { id:"capital_com", name:"Capital.com", category:"Forex broker", status:"adapter_pending", detail:"REST/WebSocket API; Qoin adapter pending.", selectable:true },
  { id:"deriv", name:"Deriv", category:"Forex broker", status:"adapter_pending", detail:"OAuth/WebSocket API; account authorization and adapter pending.", selectable:true },
  { id:"xtb", name:"XTB", category:"Forex broker", status:"adapter_pending", detail:"xAPI availability and account access must be confirmed.", selectable:true },
  { id:"pepperstone", name:"Pepperstone", category:"Forex broker", status:"adapter_pending", detail:"cTrader Open API route; broker account authorization and Qoin adapter pending.", selectable:true },
  { id:"ic_markets", name:"IC Markets", category:"Forex broker", status:"adapter_pending", detail:"cTrader Open API route; broker account authorization and Qoin adapter pending.", selectable:true },
  { id:"forex_com", name:"FOREX.com", category:"Forex broker", status:"adapter_pending", detail:"REST API; regional eligibility and Qoin adapter pending.", selectable:true },
  { id:"cmc_markets", name:"CMC Markets", category:"Forex broker", status:"adapter_pending", detail:"API access and account eligibility must be confirmed.", selectable:true },
  { id:"hfm", name:"HFM", category:"Forex broker", status:"mt5_bridge_available", detail:"Shared MT5 terminal bridge; account and bridge setup required.", selectable:true, minimumDeposit:"No account minimum stated for Cent/Premium; payment rail unconfirmed", fundingStatus:"payment_minimum_unconfirmed" },
  { id:"xm", name:"XM", category:"Forex broker", status:"mt5_bridge_available", detail:"Shared MT5 terminal bridge; account and bridge setup required.", selectable:true, minimumDeposit:"$5 (published estimate)", fundingStatus:"above_kes_200_target" },
  { id:"exness", name:"Exness", category:"Forex broker", status:"native_order_adapter_available", detail:"Native signed Trader API supports market positions and asynchronous operation reconciliation; live dispatch remains release-gated.", selectable:true, minimumDeposit:"$10 (published estimate)", fundingStatus:"above_kes_200_target" },
  { id:"fxpesa", name:"FXPesa", category:"Forex broker", status:"mt5_bridge_available", detail:"Shared MT5 terminal bridge; account and bridge setup required.", selectable:true, minimumDeposit:"Around $10 (published estimate)", fundingStatus:"above_kes_200_target" },
  { id:"fxtm", name:"FXTM", category:"Forex broker", status:"mt5_bridge_available", detail:"Shared MT5 terminal bridge; account and bridge setup required.", selectable:true, minimumDeposit:"$30 (published estimate)", fundingStatus:"above_kes_200_target" },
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
    void getQoinBrokerCatalogue().then((catalogue)=>{if(active)setDirectory(catalogue.items.map((broker)=>({id:broker.id,name:broker.name,category:broker.provider_kind==="exchange"?"Crypto exchange":"Forex broker",status:broker.execution_status,detail:broker.note,selectable:broker.selectable,minimumDeposit:broker.published_minimum_deposit,fundingStatus:broker.kes_200_funding_status})));}).catch(()=>undefined);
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
    <div className="coverage-heading"><div><p className="eyebrow">EXECUTION VENUES</p><h3>Broker collection</h3><p>Select providers for Qoin’s execution-readiness check. Users verify their email with Qoin; broker credentials are provisioned by the operator and never entered here.</p></div><span className="coverage-status">{selected.length} SELECTED · MAX 20</span></div>
    <MarketCoveragePanel />
    <section className="account-page-card qoin-connected-broker-accounts" aria-label="Broker accounts connected to this Qoin user">
      <div className="coverage-heading"><div><p className="eyebrow">YOUR CONNECTED ACCOUNTS</p><h3>Broker accounts</h3><p>Only accounts explicitly mapped to your signed-in Qoin identity appear here.</p></div><span className="coverage-status">{accounts.length} MAPPED</span></div>
      {accountsError?<p className="account-page-status">{accountsError}</p>:accounts.length?<div className="qoin-connected-broker-list">{accounts.map((account)=><article key={account.broker_id+":"+account.account_id}>
        <div><strong>{account.account_name}</strong><small>{account.broker_id.toUpperCase()} · {account.account_type.toUpperCase()} · {account.base_currency}</small></div>
        <span className={account.trading_enabled?"is-enabled":"is-locked"}>{account.trading_enabled?"Trading enabled":"Trading locked"}</span>
      </article>)}</div>:<p className="account-page-status">No broker accounts have been mapped to this Qoin account yet. Provider account mapping is completed by the Qoin operator after server-side account verification.</p>}
    </section>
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

function LiveFundingStatus({ authenticated, onRequireAuth }: { authenticated: boolean; onRequireAuth: () => void }) {
  const [balanceKes, setBalanceKes] = useState<number | null>(null);
  const [walletStatus, setWalletStatus] = useState("Checking Qoin wallet…");
  useEffect(() => {
    if (!authenticated) {
      setBalanceKes(null);
      setWalletStatus("Sign in to view your cleared Qoin wallet balance.");
      return;
    }
    let active = true;
    const refresh = () => {
      void getQoinWalletBalance().then((wallet) => {
        if (!active) return;
        setBalanceKes(wallet.balance_kes);
        setWalletStatus("Balance reflects cleared wallet funds; pending M-Pesa deposits are not spendable.");
      }).catch((error: unknown) => {
        if (!active) return;
        setBalanceKes(null);
        setWalletStatus(error instanceof Error ? error.message : "Qoin wallet balance unavailable.");
      });
    };
    refresh();
    const timer = window.setInterval(refresh, 10000);
    return () => { active = false; window.clearInterval(timer); };
  }, [authenticated]);
  return <section className="live-funding-status" aria-label="Live trading funding eligibility">
    <div><strong>Live account · Qoin wallet</strong><span>{authenticated && balanceKes !== null ? "KES " + balanceKes.toLocaleString("en-KE", { minimumFractionDigits: 2, maximumFractionDigits: 2 }) : authenticated ? "Balance unavailable" : "Not authenticated"}</span></div>
    <p>{walletStatus}</p>
    {!authenticated ? <button className="secondary-button" onClick={onRequireAuth}>Sign in</button> : null}
    <p className="disclaimer">Live trading is locked: the Qoin server currently reports real-money execution disabled. A funded wallet is necessary but does not enable broker orders; no Live Start/Pause/Stop controls are exposed until the backend execution adapter, risk checks and operational approvals are enabled.</p>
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
  const [homeChromeVisible, setHomeChromeVisible] = useState(true);
  const homeScrollStateRef = useRef(new WeakMap<HTMLElement, { lastOffset: number; downDistance: number }>());
  const homeCarouselRef = useRef<HTMLDivElement>(null);
  function reportHomeScroll(source: HTMLElement) {
    const offset = Math.max(0, source.scrollTop);
    const state = homeScrollStateRef.current.get(source) ?? { lastOffset: 0, downDistance: 0 };
    if (offset <= 0) {
      state.lastOffset = 0;
      state.downDistance = 0;
      setHomeChromeVisible(true);
    } else {
      const delta = offset - state.lastOffset;
      if (delta > 0) {
        state.downDistance += delta;
        if (state.downDistance >= 6) setHomeChromeVisible(false);
      } else if (delta < 0) {
        state.downDistance = 0;
        setHomeChromeVisible(true);
      }
      state.lastOffset = offset;
    }
    homeScrollStateRef.current.set(source, state);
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
  const [researchExperiments, setResearchExperiments] = useState<QoinResearchExperiment[]>([]);
  const [accountOpen, setAccountOpen] = useState(false);
  const [profileOpen, setProfileOpen] = useState(false);
  const [accountPage, setAccountPage] = useState<"profile" | "notifications" | "payments" | null>(null);
  const [paymentInitialMode, setPaymentInitialMode] = useState<"deposit" | "withdraw">("deposit");
  const [authError, setAuthError] = useState("");
  const [authBusy, setAuthBusy] = useState(false);
  const [authPromptOpen, setAuthPromptOpen] = useState(false);
  const [authPromptReason, setAuthPromptReason] = useState("Sign in to continue to your Qoin account.");
  const [authEmail, setAuthEmail] = useState("");
  const [authCode, setAuthCode] = useState("");
  const [authCodeSent, setAuthCodeSent] = useState(false);
  const archivedSymbolsRef = useRef<string[] | null>(null);
  const pendingArchiveActionRef = useRef<{ symbol: string; archived: boolean } | null>(null);
  const pendingInstrumentRef = useRef<Instrument | null>(null);
  const pendingCardModeRef = useRef<{ symbol: string; mode: InstrumentMode } | null>(null);
  const pendingAlgorithmRef = useRef<{ symbol: string; algorithmId: string } | null>(null);
  const pendingAccountPageRef = useRef<"profile" | "notifications" | "payments" | null>(null);
  const pendingPaymentModeRef = useRef<"deposit" | "withdraw">("deposit");
  const [instruments, setInstruments] = useState<Instrument[]>([]);
  const [selected, setSelected] = useState<Instrument | null>(null);
  const [mechanicsTab, setMechanicsTab] = useState<"vector" | "sets" | "insight">("vector");
  const [routePath, setRoutePath] = useState(() => window.location.pathname);
  const [cardModeBySymbol, setCardModeBySymbol] = useState<Record<string, InstrumentMode>>(loadCardModes);
  const [exploreSocial,setExploreSocial]=useState<Record<string,ExploreSocialState>>(loadExploreSocialState);
  const [commentsTarget,setCommentsTarget]=useState<{id:string;symbol:string;name:string}|null>(null);
  const [commentDraft,setCommentDraft]=useState("");
  const cardModesRef = useRef(cardModeBySymbol);
  useEffect(()=>{try{window.localStorage.setItem("qoin:explore-social:v1",JSON.stringify(exploreSocial))}catch{/* optional */}},[exploreSocial]);
  const selectedMode: InstrumentMode = selected ? (cardModeBySymbol[selected.symbol] || "live") : "live";
  const exploreStocks = useMemo(() => buildExploreStockItems(instruments.filter(item => stockRegistrySymbols.includes(item.engineSymbol.toUpperCase()))), [instruments, stockRegistrySymbols]);
  const forexInstruments = useMemo(() => instruments.filter((item) => /forex|foreign.?exchange|currency|\bfx\b/i.test(String(item.market) + " " + item.symbol)), [instruments]);
  const derivativeInstruments = useMemo(() => instruments.filter((item) => /derivative|future|option|perpetual|swap/i.test(String(item.market) + " " + item.symbol)), [instruments]);
  const mobileMarketInstruments = mobileMarketTab === "Forex" ? forexInstruments : mobileMarketTab === "Stocks" ? exploreStocks : derivativeInstruments;
  const [strategy, setStrategy] = useState<QoinStrategy | null>(null);
  const [catalogue, setCatalogue] = useState<QoinAlgorithmCatalogue | null>(null);
  const [catalogueStatus, setCatalogueStatus] = useState("loading");
  const [algorithmBySymbol, setAlgorithmBySymbol] = useState<Record<string,string>>({});
  const [algorithmDecisions, setAlgorithmDecisions] = useState<Record<string,QoinVectorDecision>>({});
  const selectedAlgorithmId = selected ? (algorithmBySymbol[selected.engineSymbol] || "qoin-vector-baseline") : "qoin-vector-baseline";
  const selectedAlgorithm = catalogue?.algorithms.find((item)=>item.algorithm_id===selectedAlgorithmId);
  const [vector, setVector] = useState<QoinVectorDecision | null>(null);
  const [vectorLoading, setVectorLoading] = useState(false);
  const [vectorError, setVectorError] = useState("");
  const [vectorHistory, setVectorHistory] = useState<QoinVectorHistory[]>([]);
  const [rawEvents, setRawEvents] = useState<QoinMarketEvent[]>([]);
  const [setLedger, setSetLedger] = useState<QoinSetLedger | null>(null);
  const [setLedgerStatus, setSetLedgerStatus] = useState("Waiting for instrument selection…");
  const [showRawEvents, setShowRawEvents] = useState(true);
  const [liveBySymbol, setLiveBySymbol] = useState<Record<string, { state?: QoinMarketState; decision?: QoinVectorDecision; event?: QoinStreamUpdate["event"] }>>({});
  const [marketState, setMarketState] = useState<QoinMarketState | null>(null);
  const [streamStatus, setStreamStatus] = useState("disconnected");
  const [lastEvent, setLastEvent] = useState<QoinStreamUpdate["event"] | null>(null);
  const [notifications, setNotifications] = useState<QoinNotification[]>([]);
  const [notificationPreferences, setNotificationPreferences] = useState<QoinNotificationPreferences | null>(null);
  const [notificationPreferencesStatus, setNotificationPreferencesStatus] = useState("loading");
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
          await clearQoinPrivateCache();
        }
        if (requestGeneration !== generation) return;
        setQoinUser(user);
        if (user) setAuthPromptOpen(false);
        archivedSymbolsRef.current = null;
        if (!user) {
          setResearchExperiments([]);
          setInstruments((items) => items.map((item) => ({ ...item, archived: false })));
          return;
        }
        void getQoinResearchExperiments(30).then((response) => {
          if (requestGeneration === generation) setResearchExperiments(response.items);
        }).catch(() => {
          if (requestGeneration === generation) setResearchExperiments([]);
        });
        void getQoinArchivedSymbols().then((symbols) => {
          if (requestGeneration !== generation) return;
          const pendingAction = pendingArchiveActionRef.current;
          let nextSymbols = symbols;
          if (pendingAction?.archived && !symbols.includes(pendingAction.symbol)) nextSymbols = [...symbols, pendingAction.symbol];
          if (pendingAction && !pendingAction.archived) nextSymbols = symbols.filter((symbol) => symbol !== pendingAction.symbol);
          pendingArchiveActionRef.current = null;
          archivedSymbolsRef.current = nextSymbols;
          setInstruments((items) => items.map((item) => ({ ...item, archived: nextSymbols.includes(item.symbol) })));
          setSelected((current) => current ? { ...current, archived: nextSymbols.includes(current.symbol) } : current);
          const pendingInstrument = pendingInstrumentRef.current;
          if (pendingInstrument) {
            pendingInstrumentRef.current = null;
            navigateToInstrument({ ...pendingInstrument, archived: nextSymbols.includes(pendingInstrument.symbol) }, cardModesRef.current[pendingInstrument.symbol] || "live");
          }
          const pendingMode = pendingCardModeRef.current;
          if (pendingMode) {
            pendingCardModeRef.current = null;
            rememberCardMode(pendingMode.symbol, pendingMode.mode);
          }
          const pendingPage = pendingAccountPageRef.current;
          if (pendingPage) { pendingAccountPageRef.current = null; setAccountPage(pendingPage); if (pendingPage === "payments") setPaymentInitialMode(pendingPaymentModeRef.current); }
          if (pendingAction && nextSymbols !== symbols) {
            void saveQoinArchivedSymbols(nextSymbols).catch((error) => setAuthError(error instanceof Error ? error.message : "Could not save your archive."));
          }
        }).catch(() => {
          if (requestGeneration === generation) setAuthError("Your Archive could not be synchronized. Please try again.");
        });
      });
    } catch {
      setQoinUser(null);
      setAuthError("");
      return undefined;
    }
  }, []);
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

  function cancelAuthenticationPrompt() { if (authBusy) return; setAuthPromptOpen(false); pendingArchiveActionRef.current = null; pendingInstrumentRef.current = null; pendingCardModeRef.current = null; pendingAlgorithmRef.current = null; pendingAccountPageRef.current = null; pendingPaymentModeRef.current = "deposit"; }
  function requireAuthentication(reason = "Sign in to access this private Qoin feature.") { setAccountOpen(false); setAuthError(""); setAuthPromptReason(reason); setAuthPromptOpen(true); }
  function openAccountPage(page: "profile" | "notifications" | "payments", paymentMode: "deposit" | "withdraw" = "deposit") {
    if (!qoinUser) { pendingAccountPageRef.current = page; pendingPaymentModeRef.current = paymentMode; requireAuthentication(page === "profile" ? "Sign in to view and manage your Qoin profile." : page === "payments" ? "Sign in to manage your Qoin wallet." : "Sign in to view private research notifications."); return; }
    if (page === "payments") setPaymentInitialMode(paymentMode);
    setAccountPage(page); setAccountOpen(false); setProfileOpen(false); setNotificationsOpen(false);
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
    setMechanicsTab((algorithmBySymbol[item.engineSymbol]||"qoin-vector-baseline")==="qoin-measure-ledger-v2"?"sets":"vector");
    rememberCardMode(item.symbol, mode);
  }
  function closeInstrument() {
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
      if(selected?.symbol===item.symbol){setVector(decision);setMechanicsTab(algorithmId==="qoin-measure-ledger-v2"?"sets":"vector");}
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
    setMechanicsTab("vector");
    // Clicking an Archive/Explore card opens the standard full-page live mechanics view.
    navigateToInstrument(item, "live");
  }

  function switchInstrumentMode(item: Instrument, mode: InstrumentMode) {
    rememberCardMode(item.symbol, mode);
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

  useEffect(() => { getQoinStrategy().then(setStrategy).catch(() => setStrategy(null)); }, []);
  useEffect(() => { let active = true; getQoinAlgorithmCatalogue().then((data) => { if (active) { setCatalogue(data); setCatalogueStatus("loaded"); } }).catch(() => { if (active) setCatalogueStatus("unavailable"); }); return () => { active = false; }; }, []);
  useEffect(() => {
    let active=true;
    if(!qoinUser){setAlgorithmBySymbol({});setAlgorithmDecisions({});return;}
    setAlgorithmBySymbol({});setAlgorithmDecisions({});
    getQoinAlgorithmSelections().then(({items})=>{if(active)setAlgorithmBySymbol(Object.fromEntries(items.map((item)=>[item.symbol,item.algorithm_id==="qoin-flow-momentum"?"qoin-vector-baseline":item.algorithm_id])));})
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
    getQoinInstruments().then(({ items }) => {
      if (!active) return;
      const colors = ["#9299a5", "#82b7ff", "#4b82bd", "#91a2b9", "#82b7ff", "#cbd8eb"];
      const canonicalItems = items.filter((item): item is typeof item & { venue_id: string } =>
        typeof item.venue_id === "string" && item.venue_id.trim().length > 0);
      const canonical = canonicalItems.map((item, index) => ({
        symbol: item.symbol, engineSymbol: item.engine_symbol, name: item.name,
        market: item.asset_class, description: item.description, venue: item.venue, engineVenue: item.venue_id,
        provider: item.provider, providerStatus: item.provider_status, quoteCurrency: item.quote_currency || undefined,
        archived: archivedSymbolsRef.current?.includes(item.symbol) ?? false, color: colors[index % colors.length], demo: false,
      }));
      setInstruments((current) => [...canonical, ...current.filter((item) => item.engineVenue === "exness")]);
    }).catch(() => { /* Keep the existing collection intact when the registry is unavailable. */ });
    return () => { active = false; };
  }, []);
  useEffect(() => {
    let active = true;
    getQoinStocksInstruments()
      .then(({ items }) => {
        if (active) setStockRegistrySymbols(items.map(item => item.engine_symbol.toUpperCase()));
      })
      .catch(() => {
        if (active) setStockRegistrySymbols([]);
      });
    return () => { active = false; };
  }, []);
  useEffect(() => {
    if (!qoinUser) {
      setInstruments((current) => current.filter((item) => item.engineVenue !== "exness"));
      return;
    }
    let active = true;
    void (async () => {
      try {
        const { items } = await getQoinBrokerAccounts();
        const account = items.find((item) => item.broker_id === "exness" && item.status === "active");
        if (!account) {
          if (active) setInstruments((current) => current.filter((item) => item.engineVenue !== "exness"));
          return;
        }
        const connection = await getQoinExnessConnection(account.account_id);
        if (!active) return;
        const colors = ["#82b7ff", "#6da8f2", "#4b82bd", "#91a2b9", "#cbd8eb"];
        const mapped = [...new Set(connection.instruments)].slice(0, 120).map((instrument, index) => {
          const normalized = instrument.toUpperCase();
          const market = classifyExnessInstrument(normalized);
          if (!market) return null;
          const engineSymbol = normalized + "_EXNESS";
          return {
            symbol: engineSymbol,
            engineSymbol,
            name: normalized,
            market,
            description: "Exness account instrument · native historical and live quotes",
            venue: "Exness",
            engineVenue: "exness",
            provider: "Exness",
            providerStatus: "Connected account instrument",
            quoteCurrency: market === "FX" || market === "Crypto" ? normalized.slice(-3) : undefined,
            archived: archivedSymbolsRef.current?.includes(engineSymbol) ?? false,
            color: colors[index % colors.length],
            demo: false,
          } satisfies Instrument;
        });
        setInstruments((current) => [
          ...current.filter((item) => item.engineVenue !== "exness"),
          ...mapped.filter((item): item is NonNullable<typeof item> => item !== null),
        ]);
      } catch {
        // Keep canonical instruments available if the Exness account API is unavailable.
      }
    })();
    return () => { active = false; };
  }, [qoinUser?.uid]);

  useEffect(() => {
    if(selected) setMechanicsTab(selectedAlgorithmId==="qoin-measure-ledger-v2"?"sets":"vector");
  },[selected?.engineSymbol,selectedAlgorithmId]);

  useEffect(() => {
    if (!selected) {
      setVector(null);
      setVectorError("");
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
  }, [selected?.engineSymbol, selectedAlgorithmId, qoinUser?.uid]);


  useEffect(() => {
    if (!selected) { setVectorHistory([]); setRawEvents([]); setSetLedger(null); setSetLedgerStatus("Waiting for instrument selection…"); setMarketState(null); setLastEvent(null); return; }
    let active = true;
    setVectorHistory([]);
    setRawEvents([]);
    setSetLedger(null);
    setSetLedgerStatus("Loading derived set memberships and temporal relations…");
    getQoinMarketState(selected.engineSymbol, selected.engineVenue).then((state) => { if (active) setMarketState(state); }).catch(() => undefined);
    getQoinSetLedger(selected.engineSymbol, 1000, selected.engineVenue).then((result) => { if (active) { setSetLedger(result); setSetLedgerStatus("Loaded"); } }).catch(() => { if (active) setSetLedgerStatus("Research relations are temporarily unavailable."); });
    if (selectedAlgorithmId==="qoin-vector-baseline") getInstrumentVectorHistory(selected.engineSymbol, 500, selected.engineVenue).then((result) => { if (active) setVectorHistory(result.items); }).catch(() => undefined); else setVectorHistory([]);
    getQoinEvents(selected.engineSymbol, 1000, selected.engineVenue).then((result) => { if (active) { setRawEvents(result.items.slice().reverse()); const latest = result.items[result.items.length - 1]; setLastEvent(latest ? { event_id: latest.event_id, venue: latest.venue, symbol: latest.symbol, event_type: latest.event_type, ts_ms: latest.ts_ms, price: latest.price, size: latest.size, side: latest.side, bid: latest.bid, ask: latest.ask, bid_size: latest.bid_size, ask_size: latest.ask_size, funding_rate: latest.funding_rate, open_interest: latest.open_interest, liquidation_side: latest.liquidation_side } : null); } }).catch(() => undefined);
    return () => { active = false; };
  }, [selected?.engineSymbol, selectedAlgorithmId]);

  useEffect(() => {
    const symbols = Array.from(new Set([...instruments.map((item) => item.engineSymbol), ...(selected?.engineSymbol ? [selected.engineSymbol] : [])]));
    if (!symbols.length) return;
    let active = true;
    let ledgerRefreshTimer: ReturnType<typeof setTimeout> | null = null;
    let ledgerRefreshInFlight = false;
    let ledgerRefreshQueued = false;
    const refreshSetLedger = async () => {
      if (!active || !selected) return;
      if (ledgerRefreshInFlight) { ledgerRefreshQueued = true; return; }
      ledgerRefreshInFlight = true;
      try {
        const result = await getQoinSetLedger(selected.engineSymbol, 1000, selected.engineVenue);
        if (active) {
          setSetLedger(result);
          setSetLedgerStatus("Live · " + new Date().toLocaleTimeString());
        }
      } catch (error) {
        if (active) setSetLedgerStatus("Research relations could not be refreshed. Please try again.");
      } finally {
        ledgerRefreshInFlight = false;
        if (ledgerRefreshQueued && active) { ledgerRefreshQueued = false; void refreshSetLedger(); }
      }
    };
    const scheduleSetLedgerRefresh = () => {
      if (!selected || ledgerRefreshTimer) return;
      setSetLedgerStatus("New evidence · rebuilding V2 projection…");
      ledgerRefreshTimer = setTimeout(() => { ledgerRefreshTimer = null; void refreshSetLedger(); }, 450);
    };
    const unsubscribe = subscribeQoinStream(symbols, (update) => {
      if (!active) return;
      if (update.type === "market.update" && update.symbol) {
        const symbol = update.symbol.toUpperCase();
        if (update.decision?.action) {
          const action = update.decision.action.toUpperCase();
          const previous = previousActionRef.current[symbol];
          if ((action === "BUY" || action === "SELL") && previous !== action) {
            addNotification({ id: "signal-" + symbol + "-" + action + "-" + (update.server_ts_ms || Date.now()), symbol, title: symbol + " research signal: " + action, body: (update.decision.reason || "The engine decision changed.") + " Magnitude " + (update.decision.magnitude ?? 0).toFixed(3) + ". Research only; no order was placed.", kind: "signal", createdAt: update.server_ts_ms || Date.now(), read: false, details: JSON.stringify(update.decision, null, 2) });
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
        setLiveBySymbol((current) => ({ ...current, [symbol]: { state: update.state, decision: update.decision, event: update.event } }));
        if (selected?.engineSymbol.toUpperCase() === symbol) {
          if (update.state) setMarketState(update.state);
          if (update.event) {
            setLastEvent(update.event);
            setRawEvents((current) => [{ ...update.event, event_id: update.event?.event_id || String(update.server_ts_ms || Date.now()), venue: update.event?.venue || "stream", symbol, event_type: update.event?.event_type || "unknown", ts_ms: update.event?.ts_ms || update.server_ts_ms || Date.now() } as QoinMarketEvent, ...current].slice(0, 1000));
          }
          if (update.event) scheduleSetLedgerRefresh();
          if (update.decision && selectedAlgorithmId==="qoin-vector-baseline") {
            setVector(update.decision);
            setVectorHistory((current) => [...current.slice(-499), {
              symbol: update.decision!.symbol, decision_vector: update.decision!.decision_vector || [0, 0],
              magnitude: update.decision!.magnitude || 0, angle_radians: update.decision!.angle_radians || 0,
              action: update.decision!.action || "wait", strategy_version: update.decision!.strategy_version,
              stored_at: new Date(update.server_ts_ms || Date.now()).toISOString(),
            }]);
          }
        }
      }
      if (update.type === "stream.gap") {
        setStreamStatus("gap — resynchronizing snapshots");
        if (selected) {
          setSetLedgerStatus("Stream gap · restoring authoritative snapshots…");
          void Promise.all([
            getQoinAlgorithmDecision(selected.engineSymbol, selected.engineVenue),
            getInstrumentVectorHistory(selected.engineSymbol, 500, selected.engineVenue),
            getQoinEvents(selected.engineSymbol, 1000, selected.engineVenue),
            getQoinSetLedger(selected.engineSymbol, 1000, selected.engineVenue),
          ]).then(([decision, history, events, ledger]) => {
            if (!active) return;
            if (decision.action || decision.decision_vector) setVector(decision);
            setVectorHistory(history.items);
            setRawEvents(events.items.slice().reverse());
            setSetLedger(ledger);
            setSetLedgerStatus("Resynchronized · " + new Date().toLocaleTimeString());
          }).catch(() => {
            if (active) setSetLedgerStatus("Research relations could not be synchronized. Please try again.");
          });
        }
      }
    }, setStreamStatus);
    return () => { active = false; if (ledgerRefreshTimer) clearTimeout(ledgerRefreshTimer); unsubscribe(); };
  }, [instruments, selected?.engineSymbol, selectedAlgorithmId]);

  useEffect(() => {
    const current = selected ? liveBySymbol[selected.engineSymbol.toUpperCase()] : undefined;
    setMarketState(current?.state || null);
    setLastEvent(current?.event || null);
  }, [selected?.engineSymbol, liveBySymbol]);

  const archived = useMemo(() => instruments.filter((item) => item.archived), [instruments]);

  // Desktop always opens a real mechanics view for the first Archive item.
  // This keeps the right-hand workspace useful on a fresh/anonymous visit.
  useEffect(() => {
    const desktop = document.documentElement.dataset.qoinPlatform === "desktop"
      || window.matchMedia("(min-width: 1051px)").matches;
    if (!desktop || accountPage || routePath.startsWith("/app/instrument/") || selected || !archived.length) return;
    const first = archived[0];
    setSelected(first);
    setMechanicsTab((algorithmBySymbol[first.engineSymbol] || "qoin-vector-baseline") === "qoin-measure-ledger-v2" ? "sets" : "vector");
  }, [archived, selected, accountPage, routePath, algorithmBySymbol]);

  void CardContributionGraph;
  const decisionStrategy = strategy;

  function openExploreComments(id:string,symbol:string,name:string){setCommentsTarget({id,symbol,name});setCommentDraft("")}
  function submitExploreComment(){if(!commentsTarget||!commentDraft.trim())return;const comment:ExploreComment={id:"comment-"+Date.now(),author:qoinUser?.displayName||qoinUser?.email?.split("@")[0]||"Guest",body:commentDraft.trim(),createdAt:Date.now()};setExploreSocial(current=>({...current,[commentsTarget.id]:{liked:current[commentsTarget.id]?.liked||false,likes:current[commentsTarget.id]?.likes||0,comments:[...(current[commentsTarget.id]?.comments||[]),comment]}}));setCommentDraft("")}
  function toggleExploreLike(id:string){setExploreSocial(current=>{const previous=current[id]||{liked:false,likes:0,comments:[]};const liked=!previous.liked;return {...current,[id]:{...previous,liked,likes:Math.max(0,previous.likes+(liked?1:-1))}}})}

  function toggleArchive(symbol: string) {
    const target = instruments.find((item) => item.symbol === symbol);
    if (!target) return;
    if (!qoinUser) {
      pendingArchiveActionRef.current = { symbol, archived: !target.archived };
      requireAuthentication(target.archived ? "Sign in to remove this instrument from your private Archive." : "Sign in to save this instrument to your private Archive.");
      return;
    }
    if (archivedSymbolsRef.current === null) {
      setAuthError("Your archive is still syncing. Please try again in a moment.");
      return;
    }
    const previousSymbols = archivedSymbolsRef.current;
    const nextSymbols = target.archived ? previousSymbols.filter((value) => value !== symbol) : [...previousSymbols, symbol];
    archivedSymbolsRef.current = nextSymbols;
    setInstruments((items) => items.map((item) => item.symbol === symbol ? { ...item, archived: !item.archived } : item));
    setSelected((current) => current?.symbol === symbol ? { ...current, archived: !current.archived } : current);
    void saveQoinArchivedSymbols(nextSymbols).catch(() => {
      if (archivedSymbolsRef.current === nextSymbols) {
        archivedSymbolsRef.current = previousSymbols;
        setInstruments((items) => items.map((item) => ({ ...item, archived: previousSymbols.includes(item.symbol) })));
        setSelected((current) => current?.symbol === symbol ? { ...current, archived: target.archived } : current);
      }
      setAuthError("Your Archive could not be saved. Please try again.");
    });
  }

  async function persistResearchRun(manifest: Record<string, unknown>, result: Record<string, unknown>) {
    if (!qoinUser) throw new Error("Sign in to save backtest results to your private Archive.");
    const experimentId = "ui-" + Date.now().toString(36) + "-" + window.crypto.randomUUID().replace(/-/g, "");
    const fingerprint = await researchFingerprint({ experiment_id: experimentId, manifest, result });
    const acknowledgement = await saveQoinResearchExperiment({
      experiment_id: experimentId,
      experiment_fingerprint: fingerprint,
      manifest,
      result,
    });
    if (!acknowledgement.persisted) throw new Error("The research result was not saved.");
    setResearchExperiments((items) => [{
      experiment_id: experimentId,
      experiment_fingerprint: fingerprint,
      owner_uid: qoinUser.uid,
      schema_version: 1,
      manifest,
      result,
      created_at_ms: Date.now(),
    }, ...items.filter((item) => item.experiment_id !== experimentId)]);
  }

  return (
    <div className={"qoin-shell " + (selected && selectedMode === "live" ? "qoin-mechanics-active" : "")}>
      <header className={"topbar " + (!selected && !accountPage && !homeChromeVisible ? "home-chrome-hidden" : "home-chrome-visible")}>
        <a className="brand" href="/" aria-label="Qoin home">Qoin</a>
        <button type="button" className="mobile-header-menu" aria-label="Open menu" aria-haspopup="menu" aria-expanded={accountOpen} onClick={() => setAccountOpen((value) => !value)}>{qoinUser?.photoURL ? <img className="mobile-header-avatar" src={qoinUser.photoURL} alt="" /> : <span aria-hidden="true">☰</span>}</button>
        <div className="topbar-right"><button className="avatar" aria-label="Account menu" aria-expanded={accountOpen} onClick={() => setAccountOpen((value) => !value)}>{qoinUser?.photoURL ? <img src={qoinUser.photoURL} alt="" /> : (qoinUser?.displayName || qoinUser?.email || "Q").slice(0,1).toUpperCase()}</button></div>
        {accountOpen && <section className="account-menu" aria-label="Account menu">
          <div className="account-identity"><strong>{qoinUser?.displayName || qoinUser?.email || "Guest"}</strong><small>{qoinUser ? "Signed in with email" : "Not signed in"}</small></div>
          <button onClick={() => { setAccountOpen(false); setAccountPage(null); goToHomeSlide("Archive"); closeInstrument(); }}>Archive</button>
          <button onClick={() => { setAccountOpen(false); setAccountPage(null); goToHomeSlide("Explore"); closeInstrument(); }}>News</button>
          {qoinUser ? <>
            <button onClick={() => openAccountPage("profile")}>Profile</button>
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
      {selected && selectedMode === "live" ? <LiveFundingStatus authenticated={Boolean(qoinUser)} onRequireAuth={() => requireAuthentication("Sign in to view your Qoin wallet and live account eligibility.")} /> : null}
      {authPromptOpen && !qoinUser && <div className="auth-overlay" role="presentation" onMouseDown={(event) => { if (event.target === event.currentTarget) cancelAuthenticationPrompt(); }}>
        <section className="auth-dialog qoin-google-auth" role="dialog" aria-modal="true" aria-labelledby="qoin-auth-title" aria-describedby="qoin-auth-description">
          <button type="button" className="auth-dialog-close qoin-auth-dismiss" aria-label="Close sign in" disabled={authBusy} onClick={cancelAuthenticationPrompt}>×</button>
          <div className="qoin-auth-brand" aria-hidden="true">Q</div>
          <p className="eyebrow">YOUR MARKETS. YOUR RESEARCH.</p>
          <h2 id="qoin-auth-title">Welcome to Funspot</h2>
          <p id="qoin-auth-description" className="auth-gate-copy">{authPromptReason} Your Archive and market research remain available to explore without an account.</p>
          <form onSubmit={(event) => { event.preventDefault(); if (authCodeSent) void verifyEmailCode(); else void requestEmailVerificationCode(); }}>
            <label htmlFor="funspot-auth-email" style={{ display:"block", color:"#667085", fontSize:13, marginBottom:6 }}>Email address</label>
            <input id="funspot-auth-email" type="email" autoComplete="email" value={authEmail} onChange={(event) => setAuthEmail(event.target.value)} placeholder="you@example.com" disabled={authBusy} required style={{ boxSizing:"border-box", width:"100%", minHeight:46, border:"1px solid #D0D5DD", borderRadius:10, padding:"0 13px", marginBottom:10, background:"#FFFFFF", color:"#172033" }} />
            {authCodeSent ? <>
              <p className="auth-gate-copy">Enter the six-digit code sent to {authEmail}. It expires in 10 minutes.</p>
              <input aria-label="Six-digit email verification code" inputMode="numeric" autoComplete="one-time-code" pattern="[0-9]{6}" maxLength={6} value={authCode} onChange={(event) => setAuthCode(event.target.value.replace(/[^0-9]/g,"").slice(0,6))} placeholder="000000" disabled={authBusy} required style={{ boxSizing:"border-box", width:"100%", minHeight:46, border:"1px solid #D0D5DD", borderRadius:10, padding:"0 13px", marginBottom:10, background:"#FFFFFF", color:"#172033", letterSpacing:6, textAlign:"center" }} />
            </> : null}
            <button type="submit" className="qoin-email-auth-button" disabled={authBusy || (authCodeSent && authCode.length !== 6)}>
              {authBusy ? "Please wait…" : authCodeSent ? "Verify email and continue" : "Continue with email"}
            </button>
          </form>
          {authCodeSent ? <button type="button" onClick={() => void requestEmailVerificationCode()} disabled={authBusy} style={{ background:"none", border:0, color:"#2563EB", padding:"10px 0", cursor:"pointer" }}>Resend code</button> : null}
          <div style={{ display:"flex", alignItems:"center", gap:12, margin:"16px 0", color:"#98A2B3", fontSize:11 }}><span style={{ flex:1, height:1, background:"#EAECF0" }} />OR<span style={{ flex:1, height:1, background:"#EAECF0" }} /></div>
          <button type="button" className="qoin-email-auth-button" onClick={() => void continueWithGoogle()} disabled={authBusy}>
            {authBusy ? "Connecting…" : "Continue with Google"}
          </button>
          {authError && <p className="auth-gate-error" role="alert">{authError}</p>}
          <p className="auth-gate-footnote">Use an email verification code or your Google account. Your private research remains associated with your authenticated Funspot account.</p>
        </section>
      </div>}
      {authError && !authPromptOpen && <div className="auth-inline-error" role="alert"><span>{authError}</span><button type="button" aria-label="Dismiss message" onClick={() => setAuthError("")}>×</button></div>}
      <div className={"workspace qoin-workspace " + (selected ? "research-route-active" : "")}>
        {accountPage ? (accountPage === "profile" ? <main className="qoin-account-page">
        <div className="account-page-heading"><div><p className="eyebrow">YOUR ACCOUNT</p><h1>Profile</h1><p>Manage your identity and account security.</p></div><button className="secondary-button" onClick={() => setAccountPage(null)}>Back to research</button></div>
        <section className="account-page-card">
          <div className="account-page-identity">
            <div className="account-page-avatar">{qoinUser?.photoURL ? <img src={qoinUser.photoURL} alt="" /> : (qoinUser?.displayName || qoinUser?.email || "Q").slice(0,1).toUpperCase()}</div>
            <div><h2>{qoinUser?.displayName || "Qoin user"}</h2><p>{qoinUser?.email || "Email unavailable"}</p><span>Email verified</span></div>
          </div>
          <div className="account-page-actions"><button className="secondary-button" onClick={() => { void signOutQoinUser().then(() => { setAccountPage(null); setAuthError(""); }).catch((error: unknown) => setAuthError(error instanceof Error ? error.message : "Sign out failed. Try again.")); }}>Sign out</button></div>
        </section>
         <DemoProfileSummary />
        <section className="account-page-card"><p className="eyebrow">PAYMENTS</p><h2>M-Pesa wallet</h2><p>Your wallet balance and Safaricom deposit/withdrawal history are linked to this signed-in Qoin account.</p><button className="secondary-button" onClick={()=>openAccountPage("payments")}>Open wallet and M-Pesa</button></section>
        <BrokerCollectionPanel />
        <section className="account-page-card"><p className="eyebrow">PRIVACY</p><h2>Your research stays yours</h2><p>Saved instruments and account-specific research selections are associated with your authenticated Qoin account.</p><button className="secondary-button" onClick={()=>{setAccountPage(null);goToHomeSlide("Archive");}}>Open your Archive</button></section>
        <section className="account-page-card"><p className="eyebrow">PREFERENCES</p><h2>Research and notification preferences</h2><p>Choose which account alerts Qoin should send. These settings are saved to your account.</p>
          {notificationPreferences ? <div className="account-preference-list">
            {([["market_alerts","Market research updates","Changes affecting instruments in your Archive"],["security_alerts","Security alerts","Important account and access events"],["system_alerts","System updates","Service availability and platform notices"]] as Array<[keyof QoinNotificationPreferences,string,string]>).map(([key,label,description])=><label className="account-preference-row" key={key}><span><strong>{label}</strong><small>{description}</small></span><input type="checkbox" checked={notificationPreferences[key]} onChange={(event)=>void changeNotificationPreference(key,event.target.checked)} /></label>)}
          </div> : <p className="account-page-status">{notificationPreferencesStatus}</p>}
          {notificationPreferences ? <p className="account-page-status">{notificationPreferencesStatus}</p> : null}
        </section>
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
            <section className="qoin-home-slide qoin-list-view" aria-label="Archive" onScroll={(event) => reportHomeScroll(event.currentTarget)}>
              {archived.length ? <div className="instrument-list">{archived.map((item) => { const id = "archive:" + item.symbol.toUpperCase(); return <InstrumentCard key={item.symbol} item={item} onOpen={() => openInstrument(item)} mode={cardModeBySymbol[item.symbol] || "live"} onSwitchMode={(mode) => switchInstrumentMode(item, mode)} live={{ ...liveBySymbol[item.engineSymbol.toUpperCase()], decision: algorithmDecisions[item.engineSymbol.toUpperCase()] || liveBySymbol[item.engineSymbol.toUpperCase()]?.decision }} algorithmId={algorithmBySymbol[item.engineSymbol] || "qoin-vector-baseline"} algorithmVersion={catalogue?.algorithms.find((algorithm) => algorithm.algorithm_id === (algorithmBySymbol[item.engineSymbol] || "qoin-vector-baseline"))?.version || "edge-map-v1"} algorithmName={catalogue?.algorithms.find((algorithm) => algorithm.algorithm_id === (algorithmBySymbol[item.engineSymbol] || "qoin-vector-baseline"))?.display_name || (algorithmBySymbol[item.engineSymbol] || "qoin-vector-baseline")} social={exploreSocial[id]} onDiscuss={() => openExploreComments(id,item.symbol,item.name)} archiveFeatures authenticated={Boolean(qoinUser)} onRequireAuth={() => requireAuthentication("Sign in to start private backtesting.")} onPersistResearch={qoinUser ? persistResearchRun : undefined} />; })}</div> : null}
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
            <section className="qoin-home-slide qoin-explore-slide" aria-label={mobileMarketTab + " instruments"} onScroll={(event) => reportHomeScroll(event.currentTarget)}>
              <div className="instrument-list">
                {mobileMarketInstruments.length ? mobileMarketInstruments.map((item) => {
                  const id = "market:" + item.symbol.toUpperCase();
                  return <InstrumentCard key={item.symbol} item={item} onOpen={() => openInstrument(item)} sector={mobileMarketTab === "Forex" ? "Foreign exchange" : mobileMarketTab === "Stocks" ? "Equities" : "Derivatives"} social={exploreSocial[id]} onLike={() => toggleExploreLike(id)} onDiscuss={() => openExploreComments(id,item.symbol,item.name)} />;
                }) : <p className="qoin-list-empty">No {mobileMarketTab.toLowerCase()} instruments are currently listed in the market registry.</p>}
              </div>
            </section>
          </div>
        </main>}
        <aside className="desktop-profile-column" aria-label="Profile">
          <div className="desktop-profile-identity">
            <div className="desktop-profile-avatar">{qoinUser?.photoURL ? <img src={qoinUser.photoURL} alt="" /> : (qoinUser?.displayName || qoinUser?.email || "G").slice(0,1).toUpperCase()}</div>
            <div className="desktop-profile-copy">
              <strong>{qoinUser?.displayName || "Guest"}</strong>
              <span>{qoinUser?.email || "Guest profile"}</span>
              <small>{qoinUser ? "Qoin account" : "Browsing Qoin"}</small>
            </div>
          </div>
          <div className="desktop-profile-actions">
            <button type="button" onClick={() => qoinUser ? openAccountPage("profile") : requireAuthentication("Sign in to manage your Qoin profile.")}>{qoinUser ? "Account" : "Sign in"}</button>
            <button type="button" onClick={() => openAccountPage("notifications")}>Notifications{unreadNotifications ? <span>{unreadNotifications}</span> : null}</button>
            <button type="button" onClick={() => openAccountPage("payments")}>Wallet</button>
          </div>
        </aside>
        <aside className="desktop-archive-column" aria-label="Archive">
          <div className="desktop-archive-list">
            {archived.length ? archived.map((item) => { const id = "archive:" + item.symbol.toUpperCase(); return <InstrumentCard key={item.symbol} item={item} onOpen={() => openInstrument(item)} mode={cardModeBySymbol[item.symbol] || "live"} onSwitchMode={(mode) => switchInstrumentMode(item, mode)} live={{ ...liveBySymbol[item.engineSymbol.toUpperCase()], decision: algorithmDecisions[item.engineSymbol.toUpperCase()] || liveBySymbol[item.engineSymbol.toUpperCase()]?.decision }} algorithmId={algorithmBySymbol[item.engineSymbol] || "qoin-vector-baseline"} algorithmVersion={catalogue?.algorithms.find((algorithm) => algorithm.algorithm_id === (algorithmBySymbol[item.engineSymbol] || "qoin-vector-baseline"))?.version || "edge-map-v1"} algorithmName={catalogue?.algorithms.find((algorithm) => algorithm.algorithm_id === (algorithmBySymbol[item.engineSymbol] || "qoin-vector-baseline"))?.display_name || (algorithmBySymbol[item.engineSymbol] || "qoin-vector-baseline")} social={exploreSocial[id]} onDiscuss={() => openExploreComments(id,item.symbol,item.name)} archiveFeatures />; }) : <p className="qoin-list-empty">Your Archive is empty.</p>}
          </div>
        </aside>
        <section className="desktop-mechanics-dock" aria-label="Mechanics">
          {selected && selectedMode === "live" ? (
            <MechanicsScreen
              decision={vector}
              marketState={marketState}
              streamStatus={streamStatus}
              symbol={selected.symbol}
              instrumentId={selected.engineSymbol}
              market={selected.market}
              name={selected.name}
              demo={selected.demo}
              onBack={() => { if (archived[0]) setSelected(archived[0]); }}
            />
          ) : selected ? (
            <div className="desktop-mechanics-backtest-state">
              
              <h2>{selected.name}</h2>
              <p>Backtesting is open for {selected.symbol}. Switch this card to Live research to inspect the live variable mechanics.</p>
              <button type="button" onClick={() => switchInstrumentMode(selected, "live")}>Open live mechanics</button>
            </div>
          ) : (
            <div className="desktop-mechanics-empty">
              
              <p>Loading the first archived instrument…</p>
            </div>
          )}
        </section>
      </div>


      <nav className={"floating-navigation " + (!selected && !accountPage && !homeChromeVisible ? "home-chrome-hidden" : "home-chrome-visible")} aria-label="Primary navigation">
        <button type="button" className={tab === "Archive" ? "floating-nav-item active" : "floating-nav-item"} aria-label="Archive" aria-current={tab === "Archive" ? "page" : undefined} onClick={() => { setAccountPage(null); goToHomeSlide("Archive"); closeInstrument(); }}><svg className="floating-nav-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><rect x="3.5" y="4" width="17" height="4" rx="1.3"/><path d="M5 8.5v10.2A1.8 1.8 0 0 0 6.8 20.5h10.4A1.8 1.8 0 0 0 19 18.7V8.5M9 12h6"/></svg></button>
        <button type="button" className={tab === "Explore" && mobileMarketTab === "Forex" ? "floating-nav-item active" : "floating-nav-item"} aria-label="Forex" aria-current={tab === "Explore" && mobileMarketTab === "Forex" ? "page" : undefined} onClick={() => { setAccountPage(null); setMobileMarketTab("Forex"); goToHomeSlide("Explore"); closeInstrument(); }}><svg className="floating-nav-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="8.5"/><path d="M4 12h16M12 3.5c2.2 2.3 3.2 5.1 3.2 8.5s-1 6.2-3.2 8.5c-2.2-2.3-3.2-5.1-3.2-8.5S9.8 5.8 12 3.5Z"/></svg></button>
        <button type="button" className={tab === "Explore" && mobileMarketTab === "Stocks" ? "floating-nav-item active" : "floating-nav-item"} aria-label="Stocks" aria-current={tab === "Explore" && mobileMarketTab === "Stocks" ? "page" : undefined} onClick={() => { setAccountPage(null); setMobileMarketTab("Stocks"); goToHomeSlide("Explore"); closeInstrument(); }}><svg className="floating-nav-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="M4 19.5V13M10 19.5V8M16 19.5V4.5M22 19.5H2"/></svg></button>
        <button type="button" className={tab === "Explore" && mobileMarketTab === "Derivatives" ? "floating-nav-item active" : "floating-nav-item"} aria-label="Derivatives" aria-current={tab === "Explore" && mobileMarketTab === "Derivatives" ? "page" : undefined} onClick={() => { setAccountPage(null); setMobileMarketTab("Derivatives"); goToHomeSlide("Explore"); closeInstrument(); }}><svg className="floating-nav-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="M4 18.5 9 13l3 2.5 7-8M14 7.5h5v5M4 21h16"/></svg></button>
      </nav>



      {selected ? selectedMode === "live" ? <MechanicsScreen decision={vector} marketState={marketState} streamStatus={streamStatus} symbol={selected.symbol} instrumentId={selected.engineSymbol} market={selected.market} name={selected.name} demo={selected.demo} onBack={closeInstrument} onSwitchMode={(mode) => switchInstrumentMode(selected, mode)} /> : <main className="instrument-page-shell"><section className="vector-modal mechanics-modal instrument-page" aria-labelledby="vector-title">
        <header className="instrument-page-header"><div><button className="instrument-back-link" onClick={closeInstrument}>← Back to {tab === "Archive" ? "Archive" : "Explore"}</button><p className="eyebrow">{selectedMode === "backtest" ? "HISTORICAL RESEARCH" : "LIVE MARKET RESEARCH"}</p><h1 id="vector-title">{selected.name}</h1><p>{selected.symbol} <i>·</i> {selected.market} <i>·</i> {selected.venue}</p></div><div className="instrument-page-header-actions"><div className="instrument-mode-switch" role="group" aria-label="Research mode"><button type="button" aria-pressed={false} className="" onClick={()=>switchInstrumentMode(selected,"live")}>Live research</button><button type="button" aria-pressed={true} className="active" onClick={()=>switchInstrumentMode(selected,"backtest")}>Backtest</button></div><button type="button" className="instrument-save-button" onClick={() => document.getElementById("qoin-derivatives-research")?.scrollIntoView({ behavior: "smooth", block: "start" })}>Derivatives research</button><button className="instrument-save-button" onClick={() => toggleArchive(selected.symbol)}>{selected.archived ? "In your Archive ✓" : "＋ Save to Archive"}</button></div></header>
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
            <div className="vector-intro"><div><strong>Backtest mechanics</strong><p>Replay the algorithm selected on this instrument's card, pinned to its exact version. Every simulated decision and fill remains inspectable.</p></div><span className="preview-tag">RESEARCH ONLY</span></div>
            <section className="backtest-method-panel" aria-label="Historical replay mechanics">
              <div className="attention-heading"><strong>How the replay progresses</strong><span>Deterministic · event-time ordered</span></div>
              <ol>
                <li><strong>Build the historical tape.</strong> Load persisted events for this instrument and selected venue, ordered by event timestamp and event ID.</li>
                <li><strong>Reconstruct evidence.</strong> Rebuild the selected algorithm's event state and empirical measures from observations available up to each timestamp.</li>
                <li><strong>Evaluate decisions.</strong> Apply the pinned algorithm version and its own gates; BUY, SELL and WAIT decisions are counted separately.</li>
                <li><strong>Simulate execution.</strong> A signal can fill only on a strictly later eligible trade or book event. Book buys use ask and sells use bid; latency and liquidity participation constrain fills.</li>
                <li><strong>Account for costs.</strong> Fees, slippage, market impact and recorded funding cashflows flow into equity, realized P/L and drawdown.</li>
                <li><strong>Audit the result.</strong> Inspect fills, pending orders, raw-event gaps, assumptions and cost-stress scenarios. No broker order is submitted.</li>
              </ol>
              <p className="disclaimer">This is a replay of events already stored by Qoin, not a complete historical market-data download. Missing observations remain missing; the replay reports gaps rather than inventing candles or prices.</p>
            </section>
            {selectedAlgorithmId==="qoin-measure-ledger-v2" ? <MeasureLedgerDecisionPanel decision={vector} /> : <><VectorMap decision={vector} history={vectorHistory} /><FeatureSpace decision={vector} />{vector ? <><DecisionTracePanel decision={vector} /><DecisionInsightPanel decision={vector} /></> : <p className="disclaimer">{vectorError || "No decision is available for the selected algorithm yet."}</p>}<ResearchLedger decision={vector} history={vectorHistory} events={rawEvents} /></>}
            <SetLedgerPanel ledger={setLedger} status={setLedgerStatus} />
            <BacktestPanel symbol={selected.engineSymbol} venue={selected.engineVenue} provider={selected.provider} assetClass={selected.market} quoteCurrency={selected.quoteCurrency||""} algorithmId={selectedAlgorithmId} algorithmVersion={selectedAlgorithm?.version||(selectedAlgorithmId==="qoin-measure-ledger-v2"?"measure-ledger-v2":"edge-map-v1")} algorithmName={selectedAlgorithm?.display_name||selectedAlgorithmId} authenticated={Boolean(qoinUser)} onRequireAuth={() => requireAuthentication("Sign in to start private backtesting.")} />
            <DerivativesResearchPanel key={selected.symbol} initialSpot={marketState?.last_price} authenticated={Boolean(qoinUser)} onRequireAuth={() => requireAuthentication("Sign in to use derivatives research.")} />
          </section> : mechanicsTab === "insight" ? <DecisionInsightPanel decision={vector} /> : selectedAlgorithmId==="qoin-measure-ledger-v2" ? <><MeasureLedgerDecisionPanel decision={vector} /><SetLedgerPanel ledger={setLedger} status={setLedgerStatus} /></> : mechanicsTab === "vector" ? <>
          <div className="vector-intro"><div><strong>Vector space</strong><p>Actual seven-force engine features, attention interactions and connected decision output.</p></div><span className="preview-tag">{streamStatus.toUpperCase()}</span></div>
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
                {QOIN_FEATURE_NAMES.map((name, index) => {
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
                {QOIN_FEATURE_NAMES.map((name,index) => {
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

              <section className="attention-panel" aria-label="Seven by seven attention weight matrix">
                <div className="attention-heading"><strong>Attention matrix</strong><span>Each row shows how one feature attends to the others</span></div>
                <div className="attention-grid">
                  <span className="attention-corner" />
                  {QOIN_FEATURE_SHORT_NAMES.map((name) => <span className="attention-axis" key={`col-${name}`}>{name}</span>)}
                  {QOIN_FEATURE_NAMES.map((rowName, rowIndex) => (
                    <Fragment key={rowName}>
                      <span className="attention-axis attention-row-label">{QOIN_FEATURE_SHORT_NAMES[rowIndex]}</span>
                      {QOIN_FEATURE_NAMES.map((columnName, columnIndex) => {
                        const weight = vector.attention?.[rowIndex]?.[columnIndex];
                        return <span
                          className="attention-cell"
                          key={columnName}
                          title={weight == null ? `${rowName} → ${columnName}: not reported` : `${rowName} → ${columnName}: ${weight.toFixed(3)}`}
                          style={weight == null ? undefined : { background: `rgba(37, 99, 235, ${0.08 + weight * 0.82})`, color: "#eaf2ff" }}
                        >{weight?.toFixed(2) ?? "—"}</span>;
                      })}
                    </Fragment>
                  ))}
                </div>
              </section>
              <section className="strategy-map-panel">
            <div className="attention-heading"><strong>Legacy edge map · not used by active vector engine</strong><span>{decisionStrategy?.version || "Strategy unavailable"} · {decisionStrategy?.status || "unknown status"}</span></div>
            {decisionStrategy ? <>
              <div className="strategy-gates">
                <div><span>Angular threshold</span><strong>{decisionStrategy.angular_threshold_degrees.toFixed(2)}°</strong></div>
                <div><span>Magnitude threshold</span><strong>{decisionStrategy.magnitude_threshold.toFixed(3)}</strong></div>
                <div><span>Maximum spread</span><strong>{decisionStrategy.max_spread_bps.toFixed(2)} bps</strong></div>
                <div><span>Attention scale</span><strong>{decisionStrategy.attention_scale.toFixed(3)}</strong></div>
              </div>
              <div className="strategy-weights">{QOIN_FEATURE_NAMES.map((name) => <div className="strategy-weight-row" key={name}>
                <strong>{name.replaceAll("_", " ")}</strong>
                <span>Bullish <b>{decisionStrategy.bullish_weights[name]?.toFixed(3) ?? "—"}</b></span>
                <span>Bearish <b>{decisionStrategy.bearish_weights[name]?.toFixed(3) ?? "—"}</b></span>
                <span>Scale <b>{decisionStrategy.feature_scales[name]?.toFixed(3) ?? "—"}</b></span>
              </div>)}</div>
              <p className="disclaimer">Legacy MongoDB-backed edge-map parameters; the seven-force engine uses its own versioned configuration. Last update: {new Date(decisionStrategy.updated_at_ms).toLocaleString()}.</p>
            </> : <p className="provider-empty">The active strategy map could not be loaded.</p>}
          </section>
          <section className="raw-tape">
            <button className="raw-tape-toggle" onClick={() => setShowRawEvents((value) => !value)}>Raw event tape · {rawEvents.length} observations <span>{showRawEvents ? "Hide" : "Show"}</span></button>
            {showRawEvents && <div className="raw-event-list">{rawEvents.slice(0,1000).map((event) => <details key={event.event_id}><summary><span>{event.event_type.toUpperCase()}</span><b>{event.price ?? event.funding_rate ?? "—"}</b><small>{new Date(event.ts_ms).toLocaleTimeString()} · {event.venue}</small></summary><pre>{JSON.stringify(event,null,2)}</pre></details>)}</div>}
          </section>
          <p className="disclaimer">{vector.reason || "Engine research output. It is not an order or a profitability claim."}</p>
            </>
          ) : <p className="disclaimer">{vectorError || "No persisted engine vector is available for this symbol yet."}</p>}
          <p className="disclaimer">The plotted arrow is the persisted research decision vector. Feature inputs and attention links are shown above. This is not an order or a profitability claim.</p>
          </> : <div className="mechanics-set-view">
            <SetLedgerPanel ledger={setLedger} status={setLedgerStatus} />
            <ResearchLedger decision={vector} history={vectorHistory} events={rawEvents} />
            <section className="raw-tape">
              <button className="raw-tape-toggle" onClick={() => setShowRawEvents((value) => !value)}>Persisted source-event tape · {rawEvents.length} observations <span>{showRawEvents ? "Hide" : "Show"}</span></button>
              {showRawEvents && <div className="raw-event-list">{rawEvents.slice(0,1000).map((event) => <details key={event.event_id}><summary><span>{event.event_type.toUpperCase()}</span><b>{event.price ?? event.funding_rate ?? "—"}</b><small>{new Date(event.ts_ms).toLocaleTimeString()} · {event.venue}</small></summary><pre>{JSON.stringify(event,null,2)}</pre></details>)}</div>}
            </section>
          </div>}
          <DemoMechanicsChats />
        </div>
        <footer className="instrument-page-footer"><p>Research is informational. Historical replay is not a forecast, and live market data is not a live order.</p><button className="instrument-back-link" onClick={closeInstrument}>Return to {tab === "Archive" ? "Archive" : "Explore"}</button></footer>
      </section></main> : null}

      {commentsTarget?<div className="qoin-comments-backdrop" role="presentation" onMouseDown={e=>{if(e.target===e.currentTarget)setCommentsTarget(null)}}>
       <section className="qoin-comments-surface" role="dialog" aria-modal="true" aria-labelledby="qoin-comments-title">
        <header className="qoin-comments-header"><button type="button" className="qoin-comments-back" aria-label="Back to Explore" onClick={() => setCommentsTarget(null)}>←</button><div><p className="eyebrow">{commentsTarget.symbol}</p><h2 id="qoin-comments-title">Comments · {commentsTarget.name}</h2></div><button type="button" className="qoin-comments-close" aria-label="Close comments" onClick={()=>setCommentsTarget(null)}>×</button></header>
        <div className="qoin-comments-list">{(exploreSocial[commentsTarget.id]?.comments||[]).length?(exploreSocial[commentsTarget.id]?.comments||[]).map(c=><article className="qoin-comment" key={c.id}><div><strong>{c.author}</strong><time>{new Date(c.createdAt).toLocaleString()}</time></div><p>{c.body}</p></article>):<div className="qoin-comments-empty"><strong>No comments yet</strong><p>Be the first to join this discussion.</p></div>}</div>
        <form className="qoin-comment-composer" onSubmit={e=>{e.preventDefault();submitExploreComment()}}><textarea value={commentDraft} onChange={e=>setCommentDraft(e.target.value)} placeholder="Message…" rows={1} maxLength={1200} aria-label="Write a comment"/><button type="submit" className="qoin-comment-send" aria-label="Send comment" title="Send comment" disabled={!commentDraft.trim()}><span aria-hidden="true">➤</span></button></form>
       </section></div>:null}
    </div>
  );
}
