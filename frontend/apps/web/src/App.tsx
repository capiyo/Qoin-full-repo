import { MultiHorizonPanel } from "./components/MultiHorizonPanel";
import { DemoArchiveCollection, DemoExploreCollection, DemoMechanicsChats, DemoProfileSummary } from "./components/DemoContent";
import { InvestmentPlanPanel } from "./components/InvestmentPlanPanel";
import { requestQoinWebPushToken } from "./firebaseMessaging";
import { Fragment, useEffect, useMemo, useRef, useState } from "react";
import type { User } from "firebase/auth";
import type { ChangeEvent } from "react";
import { signInQoinWithGoogle, signOutQoinUser, subscribeQoinAuth, uploadQoinAvatar, getQoinArchivedSymbols, saveQoinArchivedSymbols, getQoinBrokerSelections, saveQoinBrokerSelections } from "@qoin/core";
import { getQoinAlgorithmDecision, getQoinAlgorithmSelections, saveQoinAlgorithmSelection, getQoinMarketState, getInstrumentVector, getInstrumentVectorHistory, getQoinEvents, getQoinSetLedger, getQoinCalendar, getQoinHealth, getQoinInstruments, getQoinNews, getQoinStrategy, getQoinAlgorithmCatalogue, getQoinBrokerCatalogue, getQoinBrokerReadiness, getQoinNotifications, getQoinNotificationPreferences, updateQoinNotificationPreferences, recordQoinNotification, markQoinNotificationsRead, registerQoinPushToken, getQoinMarketVector, runQoinBacktest, getQoinOperatingCycle, configureQoinOperatingCycle, startQoinOperatingCycle, stopQoinOperatingCycle, getQoinPaperSession, type QoinOperatingCycleConfig, type QoinOperatingCycleSnapshot, type QoinPaperSessionSnapshot, subscribeQoinStream, QOIN_FEATURE_NAMES, type QoinAlgorithmCatalogue, type QoinHealth, type QoinVectorDecision, type QoinVectorHistory, type QoinMarketState, type QoinNewsItem, type QoinInstrument, type QoinStreamUpdate, type QoinMacroEvent, type QoinMarketEvent, type QoinSetLedger, type QoinMarketVectorResponse, type QoinStrategy, type QoinBacktestResult, type QoinNotificationPreferences } from "@qoin/core";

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
};

type Tab = "Archive" | "Explore";
type InstrumentMode = "live" | "backtest";
type ExploreComment = { id:string; author:string; body:string; createdAt:number };
type ExploreSocialState = { liked:boolean; comments:ExploreComment[] };
function loadExploreSocialState():Record<string,ExploreSocialState>{try{const raw=window.localStorage.getItem("qoin:explore-social:v1");if(!raw)return {};const parsed:unknown=JSON.parse(raw);if(!parsed||typeof parsed!=="object"||Array.isArray(parsed))return {};return Object.fromEntries(Object.entries(parsed).map(([key,value])=>{const item=value as Partial<ExploreSocialState>;return [key,{liked:Boolean(item?.liked),comments:Array.isArray(item?.comments)?item.comments.filter((c):c is ExploreComment=>Boolean(c&&typeof c.id==="string"&&typeof c.author==="string"&&typeof c.body==="string"&&typeof c.createdAt==="number")):[]}]}))}catch{return {}}}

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
        <defs><pattern id="grid" width="10" height="10" patternUnits="userSpaceOnUse"><path d="M 10 0 L 0 0 0 10" fill="none" stroke="#EDF3FF" strokeWidth=".45" /></pattern></defs>
        <rect width="100" height="100" fill="url(#grid)" />
        <path d="M10 8V90H94" fill="none" stroke="#3475E8" strokeWidth=".8" />
        <path d="M10 90L94 90 M10 90L10 8" stroke="#3475E8" strokeWidth=".5" strokeDasharray="2 2" />
        {points.length > 1 && <polyline points={trajectory} fill="none" stroke="#2867DC" strokeWidth="1.1" strokeLinejoin="round" />}
        {nativeMotion.length ? nativeMotion.map((item) => <circle key={item.id} cx={10 + (item.x + 1) * 40} cy={90 - (item.y + 1) * 40} r="1.25" fill="#2867DC" opacity=".78" style={{ transition: "cx 420ms ease, cy 420ms ease" }} />) : history.map((item, index) => { const [px, py] = project(item); return <circle key={item.stored_at || index} cx={px} cy={py} r="1.5" fill="#2867DC" />; })}
        {decision?.decision_vector ? <><line x1="10" y1="90" x2={x} y2={y} stroke="#2867DC" strokeWidth="1.8" /><circle cx={x} cy={y} r="3.8" fill="#2867DC" stroke="white" strokeWidth="1.2" /><circle cx="10" cy="90" r="2" fill="#94a3b8" /></> : <text x="50" y="48" textAnchor="middle" fill="#94a3b8" fontSize="5">NO VECTOR YET</text>}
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
      }).join(" ")} fill="none" stroke="#e5ebf4" strokeWidth=".5" />)}
      {labels.map((label, i) => {
        const angle = -Math.PI / 2 + i * (Math.PI * 2 / labels.length);
        return <g key={label}><line x1="50" y1="50" x2={50 + Math.cos(angle) * 35} y2={50 + Math.sin(angle) * 35} stroke="#e5ebf4" strokeWidth=".5" /><text x={50 + Math.cos(angle) * 43} y={50 + Math.sin(angle) * 43} textAnchor="middle" dominantBaseline="middle" fill="#7f8da1" fontSize="4.5">{label}</text></g>;
      })}
      {completeProfile && <><polygon points={polygon} fill="#3475e8" fillOpacity=".16" stroke="#2867DC" strokeWidth="1.2" />{coordinates.map((point,i) => point ? <circle key={labels[i]} cx={point[0]} cy={point[1]} r="1.8" fill="#2867DC" /> : null)}</>}
      {!completeProfile && <text x="50" y="52" textAnchor="middle" fill="#94a3b8" fontSize="5">{decision ? "INCOMPLETE INPUTS" : "NO FEATURE VECTOR"}</text>}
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
  return <section aria-label="Research decision and evidence ledger" style={{ display: "grid", gap: 12, padding: 16, border: "1px solid #244B33", borderRadius: 16, background: "#14231B" }}>
    <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 12, flexWrap: "wrap" }}>
      <div><strong style={{ color: "#EDF5EF", fontSize: 14 }}>Decision &amp; evidence ledger</strong><p style={{ margin: "4px 0 0", color: "#9AADA0", fontSize: 10 }}>A readable history of engine evaluations and their recorded market evidence.</p></div>
      <span style={{ color: "#9DE4B0", fontSize: 10, fontWeight: 800 }}>{records.length} RECORDS</span>
    </div>
    {records.length ? <div style={{ display: "grid", gap: 8 }}>
      {records.map((record) => <details key={record.id} style={{ padding: "11px 12px", border: "1px solid #244B33", borderRadius: 11, background: record.kind === "decision" ? "#1B3827" : "#14231B" }}>
        <summary style={{ display: "flex", alignItems: "center", gap: 9, cursor: "pointer", listStyle: "none", flexWrap: "wrap" }}>
          <span style={{ minWidth: 76, color: record.kind === "decision" ? "#9DE4B0" : "#9AADA0", fontSize: 9, fontWeight: 800, textTransform: "uppercase" }}>{record.kind}</span>
          <strong style={{ flex: "1 1 180px", color: "#D7E5DA", fontSize: 11, textTransform: "capitalize" }}>{record.title}</strong>
          <small style={{ color: "#819789", fontSize: 9 }}>{formatTime(record.timestamp)}</small>
        </summary>
        <p style={{ margin: "9px 0 5px", color: "#B4C5B8", fontSize: 10, lineHeight: 1.5 }}>{record.summary}</p>
        <small style={{ color: "#9AADA0", fontSize: 9 }}>Source reference · {record.reference}</small>
      </details>)}
    </div> : <div style={{ padding: 16, borderRadius: 11, background: "#101B14", color: "#9AADA0", fontSize: 11 }}>No persisted evidence or decision records are available for this instrument yet.</div>}
    <p style={{ margin: 0, color: "#819789", fontSize: 9, lineHeight: 1.5 }}>Read-only research history. These entries reflect records currently returned by the API; this view does not claim that set relationships or ledger-grade immutable audit storage are implemented.</p>
  </section>;
}


function VectorSpaceMechanics({ decision, marketState, lastEvent, marketVector, history }: { decision: QoinVectorDecision | null; marketState: QoinMarketState | null; lastEvent: QoinStreamUpdate["event"] | null; marketVector: QoinMarketVectorResponse | null; history: QoinVectorHistory[] }) {
  const names = QOIN_FEATURE_NAMES;
  const raw = names.map((name) => decision?.features?.[name]);
  const attended = names.map((_, index) => decision?.attended_features?.[index]);
  const attention = decision?.attention ?? [];
  const directions = names.map((_, index) => -Math.PI / 2 + index * (Math.PI * 2 / Math.max(names.length, 1)));
  const endpoints = attended.map((value, index) => value == null ? null : ({
    x: 50 + Math.cos(directions[index]) * Math.max(-1, Math.min(1, value)) * 34,
    y: 50 - Math.sin(directions[index]) * Math.max(-1, Math.min(1, value)) * 34,
  }));
  const links = names.flatMap((_, from) => names.map((__, to) => ({ from, to, weight: attention[from]?.[to] ?? 0 })).filter((link) => link.from !== link.to && link.weight >= 0.18 && endpoints[link.from] !== null && endpoints[link.to] !== null))
    .sort((a, b) => b.weight - a.weight).slice(0, 12);
  const output = decision?.decision_vector;
  const attentionCount = decision?.attention?.flat().filter((value) => Number.isFinite(value)).length ?? 0;
  const orderedHistory = history.slice().sort((a,b)=>Date.parse(a.stored_at || "")-Date.parse(b.stored_at || ""));
  const previousOutput = orderedHistory.length > 1 ? orderedHistory[orderedHistory.length-2].decision_vector : null;
  const latestOutput = orderedHistory.length ? orderedHistory[orderedHistory.length-1].decision_vector : null;
  const outputSpacing = previousOutput && latestOutput ? Math.hypot(latestOutput[0]-previousOutput[0],latestOutput[1]-previousOutput[1]) : null;
  const pressureBlades = (decision?.feature_trace || []).filter((feature)=>feature.directional_contribution!=null).slice().sort((a,b)=>Math.abs(b.directional_contribution??0)-Math.abs(a.directional_contribution??0)).slice(0,7);
  return <section className="vector-space-mechanics" aria-label="Seven-force vector space and output">
    <div className="attention-heading"><strong>Vector space · seven engine dimensions</strong><span>2D projection of the actual R⁷ feature state</span></div>
    <p className="disclaimer"><strong>Pulse</strong> describes how actively new market events are arriving. <strong>Attend</strong> describes how the engine weights the seven inputs before combining them. The connecting lines are recorded attention weights, not proof that one variable caused another.</p>
    <div className="vector-state-insights"><div><span>Pulse · event intensity</span><strong>{marketState?.event_intensity?.toFixed(5) ?? "—"}</strong><small>Observed market-event activity; no value is shown until the provider supplies it.</small></div><div><span>Attend · attention weights</span><strong>{attentionCount ? `${attentionCount}/49 weights` : "Not reported"}</strong><small>Recorded input-to-input weighting in the engine matrix.</small></div><div><span>Output-vector spacing</span><strong>{outputSpacing == null ? "Not enough history" : outputSpacing.toFixed(6)}</strong><small>Euclidean change between the two latest stored output vectors.</small></div></div>
    <section className="pressure-blade-panel"><div className="attention-heading"><strong>Pressure blades · variable contributions</strong><span>Recorded feature trace</span></div>{pressureBlades.length ? pressureBlades.map((feature)=><div className="pressure-blade-row" key={feature.name}><div><strong>{explainQoinFeature(feature.name)}</strong><small>{feature.name.replaceAll("_"," ")} · observed {feature.raw_value.toFixed(4)} · normalized {feature.normalized_value.toFixed(4)}</small></div><b>{feature.directional_contribution?.toFixed(4) ?? "—"}</b></div>) : <p className="disclaimer">Feature-level pressure-blade contributions were not returned for this decision.</p>}</section>
    <div className="live-mechanics-readout" aria-live="polite">
      <div><span>Live input · {lastEvent?.venue || "waiting for provider"}</span><strong>{lastEvent?.event_type?.replaceAll("_"," ") || "No incoming event"}</strong></div>
      <div><span>Last price</span><strong>{marketState?.last_price?.toLocaleString(undefined,{maximumFractionDigits:8}) ?? "—"}</strong></div>
      <div><span>Flow imbalance</span><strong>{marketState?.order_flow_imbalance?.toFixed(5) ?? "—"}</strong></div>
      <div><span>Event intensity</span><strong>{marketState?.event_intensity?.toFixed(5) ?? "—"}</strong></div>
      <div><span>Spread · bps</span><strong>{marketState?.spread_bps?.toFixed(3) ?? "—"}</strong></div>
      <div><span>Open interest</span><strong>{marketState?.open_interest?.toLocaleString(undefined,{maximumFractionDigits:4}) ?? "—"}</strong></div>
      <div><span>Funding rate</span><strong>{marketState?.funding_rate?.toFixed(7) ?? "—"}</strong></div>
      <div><span>Source timestamp</span><strong>{lastEvent?.ts_ms ? new Date(lastEvent.ts_ms).toLocaleTimeString() : "—"}</strong></div>
    </div>
    <div className="live-mechanics-readout">
      <div><span>Shared market vector · 53 axes</span><strong>{marketVector && "coordinates" in marketVector ? `${Object.values(marketVector.coordinates).filter((coordinate) => coordinate.status === "observed").length}/53 observed · ${Object.values(marketVector.coordinates).filter((coordinate) => coordinate.status === "missing").length} missing` : marketVector?.status === "warming_up" ? "Warming up · awaiting source evidence" : "No shared vector available"}</strong></div>
      <div><span>Vector source</span><strong>{marketVector && "coordinates" in marketVector ? `${marketVector.venue} · ${marketVector.timeframe} · ${new Date(marketVector.event_time_cutoff_ms).toLocaleTimeString()}` : "Venue-scoped, causal snapshot"}</strong></div>
    </div>
    <p className="disclaimer">Each radial basis direction represents one normalized engine feature. Arrow length and sign use its attended value. The plot is a fixed 2D projection for inspection; calculations remain in seven dimensions. The bullish/bearish decision vector lives in a separate output space below.</p>
    <div className="vector-space-layout">
      <div className="vector-space-plot">
        <svg viewBox="0 0 100 100" role="img" aria-label="Seven-force feature vectors, directed attention links and resultant decision vector">
          <defs>
            <pattern id="qoin-vector-grid" width="10" height="10" patternUnits="userSpaceOnUse"><path d="M10 0H0V10" fill="none" stroke="#263b33" strokeWidth=".35"/></pattern>
            <marker id="qoin-attention-arrow" markerWidth="5" markerHeight="5" refX="4" refY="2.5" orient="auto"><path d="M0 0L5 2.5L0 5Z" fill="#D6A85C"/></marker>
          </defs>
          <rect width="100" height="100" fill="url(#qoin-vector-grid)"/>
          {[12,22,32].map((radius)=><circle key={radius} cx="50" cy="50" r={radius} fill="none" stroke="#365247" strokeWidth=".35" strokeDasharray="1.5 2"/>)}
          <path d="M5 50H95 M50 5V95" stroke="#668477" strokeWidth=".5"/>
          {links.map((link,index)=>{const from=endpoints[link.from],to=endpoints[link.to];return from&&to?<line key={index} x1={from.x} y1={from.y} x2={to.x} y2={to.y} stroke="#D6A85C" strokeWidth={0.35+link.weight*1.1} opacity={0.18+link.weight*.55} markerEnd="url(#qoin-attention-arrow)"/>:null;})}
          {endpoints.map((point,index)=>point ? <g key={names[index]}>
            <line x1="50" y1="50" x2={point.x} y2={point.y} stroke={["#64A7E8","#64C69B","#D9A65D","#B69AE8","#DB7E85","#72C6CF"][index%6]} strokeWidth="1.15"/>
            <circle cx={point.x} cy={point.y} r="1.8" fill={["#64A7E8","#64C69B","#D9A65D","#B69AE8","#DB7E85","#72C6CF"][index%6]}/>
            <text x={50+Math.cos(directions[index])*43} y={50-Math.sin(directions[index])*43} textAnchor="middle" dominantBaseline="middle" fill="#c7d6ce" fontSize="4.1">{QOIN_FEATURE_SHORT_NAMES[index]}</text>
          </g> : null)}
          <circle cx="50" cy="50" r="1.8" fill="#e6f0e9"/>
        </svg>
        <div className="vector-space-legend"><span><i/>Feature vectors</span><span><i/>Directed attention links</span></div>
      </div>
      <div className="vector-space-readout">
        <div className="attention-heading"><strong>Coordinates</strong><span>Raw → attended</span></div>
        {names.map((name,index)=><div className="vector-coordinate-row" key={name}><span title={explainQoinFeature(name)}>{explainQoinFeature(name)}</span><strong>{raw[index]?.toFixed(4) ?? "—"} → {attended[index]?.toFixed(4) ?? "—"}</strong></div>)}
        <div className="vector-interaction-summary"><strong>Top directed attention links</strong>
          {links.slice(0,5).map((link,index)=><div key={index}><span>{names[link.from]} → {names[link.to]}</span><b>{link.weight.toFixed(4)}</b></div>)}
          {!links.length && <small>No non-diagonal attention links above 0.18 were returned.</small>}
        </div>
      </div>
    </div>
    <section className="decision-output-visual" aria-label="Resultant decision vector plotted in bullish and bearish output coordinates">
      <div className="attention-heading"><strong>Resultant vector · decision space</strong><span>Actual persisted backend coordinates</span></div>
      <div className="decision-output-layout">
        <svg viewBox="0 0 100 100" role="img" aria-label={output ? `Decision vector bullish ${output[0].toFixed(4)}, bearish ${output[1].toFixed(4)}` : "No decision vector available"}>
          <defs><marker id="qoin-resultant-arrow" markerWidth="5" markerHeight="5" refX="4" refY="2.5" orient="auto"><path d="M0 0L5 2.5L0 5Z" fill="#2867DC"/></marker></defs>
          {[15,30].map((radius)=><circle key={radius} cx="50" cy="50" r={radius} fill="none" stroke="#DCE5F0" strokeDasharray="2 2" strokeWidth=".7"/>)}
          <path d="M5 50H95 M50 5V95" stroke="#9AAAC0" strokeWidth=".8"/>
          <path d="M50 50L50 7 M50 50L93 50" stroke="#B7C5D7" strokeWidth=".6"/>
          {output ? <><line x1="50" y1="50" x2={50 + Math.max(-1,Math.min(1,output[0]))*38} y2={50 - Math.max(-1,Math.min(1,output[1]))*38} stroke="#2867DC" strokeWidth="2.1" markerEnd="url(#qoin-resultant-arrow)"/>
          <circle cx={50 + Math.max(-1,Math.min(1,output[0]))*38} cy={50 - Math.max(-1,Math.min(1,output[1]))*38} r="2.5" fill="#2867DC" stroke="#FFFFFF" strokeWidth="1"/></> : <text x="50" y="52" textAnchor="middle" fill="#8794A7" fontSize="5">NO DECISION DATA</text>}
          <circle cx="50" cy="50" r="1.7" fill="#53677F"/>
          <text x="95" y="56" textAnchor="end" fill="#2867DC" fontSize="4">Bullish +</text>
          <text x="52" y="7" fill="#159B78" fontSize="4">Bearish +</text>
          <text x="5" y="56" fill="#8794A7" fontSize="4">Bullish −</text>
          <text x="52" y="96" fill="#8794A7" fontSize="4">Bearish −</text>
        </svg>
        <div className="decision-output-readout">
          <div><span>Bullish coordinate</span><strong>{output?.[0].toFixed(6) ?? "—"}</strong></div>
          <div><span>Bearish coordinate</span><strong>{output?.[1].toFixed(6) ?? "—"}</strong></div>
          <div><span>Vector magnitude</span><strong>{output ? Math.hypot(output[0],output[1]).toFixed(6) : "—"}</strong></div>
          <div><span>Decision</span><strong className={decision?.action === "BUY" ? "decision-buy" : decision?.action === "SELL" ? "decision-sell" : ""}>{decision?.action?.toUpperCase() || "WAITING FOR DATA"}</strong></div>
        </div>
      </div>
      <p className="disclaimer">The arrow is the stored two-coordinate decision vector, not a second signal calculation. The chart clips its display to the unit frame; the exact coordinates remain printed beside it.</p>
    </section>
    <div className="vector-output-bridge">
      <div><span>Resultant decision vector · backend output</span><strong>{output ? "(" + output[0].toFixed(5) + ", " + output[1].toFixed(5) + ")" : "Not available"}</strong></div>
      <span className="vector-output-arrow">→</span>
      <div><span>Decision function result</span><strong>{decision?.action?.toUpperCase() || "WAIT"} · {decision?.reason || "No decision rationale available"}</strong></div>
    </div>
    <p className="disclaimer">Attention links are deterministic engine weights, not causal proof. The resultant vector and action are read directly from the persisted decision; the interface does not recalculate or replace them.</p>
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
  return <section aria-label="Version 2 set and relation ledger" style={{ display: "grid", gap: 12, padding: 16, border: "1px solid #244B33", borderRadius: 16, background: "#14231B", color: "#EDF5EF" }}>
    <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 10, flexWrap: "wrap" }}>
      <div><strong style={{ fontSize: 14 }}>Version 2 · Set &amp; relation ledger</strong><p style={{ margin: "4px 0 0", color: "#9AADA0", fontSize: 10 }}>Finite sets derived from persisted source events; separate from V1 signal calculations.</p></div>
      <span style={{ color: "#9DE4B0", fontSize: 9, fontWeight: 800 }}>RESEARCH · READ ONLY</span>
    </div>
    <p aria-live="polite" style={{ margin: 0, color: "#9AADA0", fontSize: 9 }}>{status}</p>
    {!ledger ? <p style={{ margin: 0, color: "#9AADA0", fontSize: 11 }}>{status}</p> : <>
      <div style={{ display: "flex", gap: 14, flexWrap: "wrap", color: "#9AADA0", fontSize: 10 }}>
        <span>Universe <strong style={{ color: "#EDF5EF" }}>{ledger.universe_count}</strong></span>
        {ledger.source_event_count != null ? <span>Source events <strong style={{ color: "#EDF5EF" }}>{ledger.source_event_count}</strong></span> : null}
        {ledger.durable_observation_count != null ? <span>Durable observations <strong style={{ color: "#EDF5EF" }}>{ledger.durable_observation_count}</strong></span> : null}
        {ledger.durable_relation_count != null ? <span>Stored relation records <strong style={{ color: "#EDF5EF" }}>{ledger.durable_relation_count}</strong></span> : null}
        {ledger.durable_history_complete != null ? <span>History <strong style={{ color: ledger.durable_history_complete ? "#9DE4B0" : "#D9BD84" }}>{ledger.durable_history_complete ? "complete" : "incomplete"}</strong></span> : null}
        {ledger.relation_coverage_complete != null ? <span>Relation coverage <strong style={{ color: ledger.relation_coverage_complete ? "#9DE4B0" : "#D9BD84" }}>{ledger.relation_coverage_complete ? "complete" : "bounded"}</strong></span> : null}
        <span>Sets <strong style={{ color: "#EDF5EF" }}>{ledger.sets.length}</strong></span>
        <span>Relations <strong style={{ color: "#EDF5EF" }}>{ledger.relations.length}</strong></span>
        <span>Invalid skipped <strong style={{ color: "#EDF5EF" }}>{ledger.skipped_invalid_events}</strong></span>
        <span>Limit <strong style={{ color: "#EDF5EF" }}>{ledger.requested_limit}</strong></span>
      </div>
      {ledger.universe_truncated ? <p style={{ margin: 0, color: "#D9BD84", fontSize: 9 }}>Universe capped at {ledger.requested_limit} source documents. Measures and relations below apply only to this returned sample.</p> : null}
      {firstSet && secondSet ? <div className="set-relationship-visual" aria-label="Observed membership overlap between the first two backend evidence sets">
        <div className="set-venn-wrap">
          <svg viewBox="0 0 320 150" role="img" aria-label={firstSet.label + " and " + secondSet.label + " observed set intersection"}>
            <circle cx="119" cy="72" r="54" fill="#9DE4B0" fillOpacity=".24" stroke="#9DE4B0" strokeWidth="1.5"/>
            <circle cx="201" cy="72" r="54" fill="#6F9D7C" fillOpacity=".24" stroke="#6F9D7C" strokeWidth="1.5"/>
            <text x="88" y="17" textAnchor="middle" fill="#9DE4B0" fontSize="9" fontWeight="700">{firstSet.label.slice(0,20)}</text>
            <text x="232" y="17" textAnchor="middle" fill="#6F9D7C" fontSize="9" fontWeight="700">{secondSet.label.slice(0,20)}</text>
            <text x="91" y="76" textAnchor="middle" fill="currentColor" fontSize="14" fontWeight="700">{Math.max(0, firstSet.measure.counting_measure - intersectionCount)}</text>
            <text x="160" y="76" textAnchor="middle" fill="currentColor" fontSize="14" fontWeight="700">{intersectionCount}</text>
            <text x="229" y="76" textAnchor="middle" fill="currentColor" fontSize="14" fontWeight="700">{Math.max(0, secondSet.measure.counting_measure - intersectionCount)}</text>
            <text x="160" y="139" textAnchor="middle" fill="#9AADA0" fontSize="8">Exclusive · shared · exclusive</text>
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
                return <span key={other.set_id} className="set-overlap-cell" title={item.label+" ∩ "+other.label+" = "+cell.count} style={{backgroundColor: `rgba(157,228,176,${0.06+cell.intensity*0.42})`}}>{cell.count}</span>;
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
            <defs><marker id={"relation-arrow-" + item.relation_id} markerWidth="5" markerHeight="5" refX="4" refY="2.5" orient="auto"><path d="M0 0L5 2.5L0 5Z" fill="#6F9D7C"/></marker></defs>
            <circle cx="7" cy="12" r="4" fill="#9DE4B0"/><line x1="12" y1="12" x2="87" y2="12" stroke="#6F9D7C" strokeWidth={item.edge_count ? "1.5" : ".7"} strokeDasharray={item.edge_count ? "none" : "2 2"} markerEnd={"url(#relation-arrow-" + item.relation_id + ")"} opacity={item.edge_count ? "1" : ".45"}/><circle cx="93" cy="12" r="4" fill="#6F9D7C"/>
            <text x="50" y="8" textAnchor="middle" fill="#B4C5B8" fontSize="5">{item.edge_count} edges</text>
          </svg>
          <span>{item.target_set.replaceAll("_"," ")}</span>
        </div>)}
        <p className="set-venn-note">An arrow means at least one ordered pair exists within the configured time window. It does not imply causation.</p>
      </section>
      <div style={{ display: "grid", gap: 7 }}>
        <strong style={{ fontSize: 11 }}>Set membership &amp; measure</strong>
        {ledger.sets.map((item) => <details key={item.set_id} style={{ padding: "9px 10px", borderRadius: 10, background: "#101B14", border: "1px solid #244B33" }}>
          <summary style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 8, cursor: "pointer", fontSize: 10 }}>
            <span>{item.label}</span><strong style={{ color: "#9DE4B0" }}>{item.measure.counting_measure} members</strong>
          </summary>
          <p style={{ margin: "7px 0 4px", color: "#9AADA0", fontSize: 9 }}>Counting measure · {item.measure.counting_measure} events · trade-size measure {item.measure.trade_size_measure.toFixed(6)} {item.measure.trade_size_unit} · observed {item.measure.trade_size_observed_count} / missing {item.measure.trade_size_missing_count}</p>
          <p style={{ margin: 0, color: "#9AADA0", fontSize: 8, overflowWrap: "anywhere" }}>Members: {item.member_event_ids.slice(0, 8).join(", ") || "∅"}{item.member_event_ids.length > 8 ? " … +" + (item.member_event_ids.length - 8) + " more" : ""}</p>
        </details>)}
      </div>
      <div style={{ display: "grid", gap: 7 }}>
        <strong style={{ fontSize: 11 }}>Temporal relations</strong>
        {ledger.relations.map((item) => <details key={item.relation_id} style={{ padding: "9px 10px", borderRadius: 10, background: "#101B14", border: "1px solid #244B33" }}>
          <summary style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 8, cursor: "pointer", fontSize: 10 }}>
            <span>{item.label}</span><strong style={{ color: "#9DE4B0" }}>{item.edge_count} edges</strong>
          </summary>
          <p style={{ margin: "7px 0 4px", color: "#9AADA0", fontSize: 9 }}>Window {item.window_ms} ms · mean lag {item.mean_lag_ms == null ? "—" : item.mean_lag_ms.toFixed(1) + " ms"}</p>
          <p style={{ margin: "0 0 6px", color: "#9AADA0", fontSize: 8 }}>{item.interpretation}</p>
          {item.edges.slice(0, 8).map((edge, index) => <p key={item.relation_id + index} style={{ margin: "3px 0", color: "#B4C5B8", fontSize: 8, overflowWrap: "anywhere" }}>{edge.from_event_id} → {edge.to_event_id} · {edge.lag_ms} ms</p>)}
          {item.edge_count > 8 ? <small style={{ color: "#9AADA0" }}>Showing 8 of {item.edge_count} relation edges{item.edges_truncated ? " (sample capped at 100)" : ""}</small> : null}
        </details>)}
      </div>
      <div style={{ display: "grid", gap: 4 }}>
        {ledger.limitations.map((item) => <p key={item} style={{ margin: 0, color: "#9AADA0", fontSize: 8, lineHeight: 1.45 }}>• {item}</p>)}
      </div>
      <small style={{ color: "#9AADA0", fontSize: 8 }}>Schema {ledger.schema_version} · {ledger.persistence}</small>
    </>}
  </section>;
}

function CardContributionGraph({decision,algorithmId}:{decision?:QoinVectorDecision;algorithmId:string}){
 const ledger=algorithmId==="qoin-measure-ledger-v2";
 const values=ledger?Object.entries(decision?.measure_components||{}).map(([name,item])=>({name,value:item.weighted_value})):(decision?.feature_trace||[]).filter(x=>x.directional_contribution!=null).map(x=>({name:x.name,value:x.directional_contribution??0}));
 const rows=values.filter(x=>Number.isFinite(x.value)).slice(0,7),max=Math.max(.000001,...rows.map(x=>Math.abs(x.value)));
 return <section className="qoin-card-graph"><div className="qoin-card-graph-heading"><strong>{ledger?"Measure contributions":"Force contributions"}</strong><span>{rows.length?"ENGINE OUTPUT":"AWAITING DATA"}</span></div>{rows.length?<svg viewBox="0 0 280 92" role="img" aria-label="Signed engine contribution graph"><line x1="114" y1="5" x2="114" y2="78" stroke="currentColor" opacity=".28" strokeDasharray="2 3"/>{rows.map((item,i)=>{const y=7+i*10,w=Math.min(76,Math.abs(item.value)/max*76),positive=item.value>=0;return <g key={item.name}><text x="108" y={y+6} textAnchor="end" fontSize="6.5" fill="currentColor">{item.name.replaceAll("_"," ").slice(0,15)}</text><rect x={positive?114:114-w} y={y} width={w} height="6" rx="2" fill={positive?"#9DE4B0":"#D98B83"}/><text x="197" y={y+6} fontSize="6.5" fill="currentColor">{item.value.toFixed(3)}</text></g>})}<text x="114" y="89" textAnchor="middle" fontSize="5.5" fill="currentColor">ZERO</text></svg>:<p>Graph appears when the selected engine returns measured inputs.</p>}</section>
}
function BacktestPanel({ symbol, venue, algorithmId, algorithmVersion, algorithmName }: { symbol: string; venue: string; algorithmId: string; algorithmVersion: string; algorithmName: string }) {
  const [capital,setCapital]=useState("10000");
  const [fee,setFee]=useState("10");
  const [slippage,setSlippage]=useState("5");
  const [latency,setLatency]=useState("0");
  const [participation,setParticipation]=useState("0.1");
  const [impact,setImpact]=useState("5");
  const [from,setFrom]=useState("");
  const [to,setTo]=useState("");
  const [result,setResult]=useState<QoinBacktestResult|null>(null);
  const [status,setStatus]=useState("");
  const [busy,setBusy]=useState(false);
  const run=async()=>{
    setBusy(true);setStatus("");setResult(null);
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
      const output=await runQoinBacktest({symbol,venue,algorithm_id:algorithmId,algorithm_version:algorithmVersion,from_ts_ms:fromMs,to_ts_ms:toMs,
        initial_capital:initialCapital,fee_bps:feeBps,slippage_bps:slippageBps,latency_ms:latencyMs,max_participation_rate:participationRate,market_impact_bps:impactBps,limit:10000});
      setResult(output);setStatus("Replay completed from persisted events.");
    } catch(error) {setStatus(error instanceof Error?error.message:"Backtest failed");}
    finally {setBusy(false);}
  };
  return <section className="backtest-panel">
    <div className="attention-heading"><strong>Historical event replay</strong><span>{algorithmName} · paper simulation</span></div>
    <p className="disclaimer">Replays only raw observations already stored in Qoin. It does not download missing history. Empty dates use the full stored range for this instrument.</p>
    <div className="backtest-controls">
      <label>From <input type="datetime-local" value={from} onChange={e=>setFrom(e.target.value)} /></label>
      <label>To <input type="datetime-local" value={to} onChange={e=>setTo(e.target.value)} /></label>
      <label>Starting capital <input type="number" min="0.01" step="any" value={capital} onChange={e=>setCapital(e.target.value)} /></label>
      <label>Fee (bps) <input type="number" min="0" step="any" value={fee} onChange={e=>setFee(e.target.value)} /></label>
      <label>Slippage (bps) <input type="number" min="0" step="any" value={slippage} onChange={e=>setSlippage(e.target.value)} /></label>
      <label>Latency (ms) <input type="number" min="0" max="60000" step="1" value={latency} onChange={e=>setLatency(e.target.value)} /></label>
      <label>Max liquidity participation (0–1) <input type="number" min="0.001" max="1" step="0.01" value={participation} onChange={e=>setParticipation(e.target.value)} /></label>
      <label>Market impact (bps) <input type="number" min="0" max="1000" step="any" value={impact} onChange={e=>setImpact(e.target.value)} /></label>
      <button onClick={run} disabled={busy}>{busy?"Replaying…":"Run replay"}</button>
    </div>
    {status && <p className="disclaimer" role="status">{status}</p>}
    {result && <>
      <div className="backtest-metrics">
        <div><span>Net P/L</span><strong>{result.net_pnl.toFixed(2)}</strong></div>
        <div><span>Net return</span><strong>{result.net_return_pct.toFixed(3)}%</strong></div>
        <div><span>Max drawdown</span><strong>{result.max_drawdown_pct.toFixed(3)}%</strong></div>
        <div><span>Final equity</span><strong>{result.final_equity.toFixed(2)}</strong></div>
        <div><span>Events / decisions</span><strong>{result.events_replayed} / {result.decisions}</strong></div>
        <div><span>Largest raw-event gap</span><strong>{(result.max_event_gap_ms / 1000).toFixed(1)}s</strong></div>
        <div><span>Gaps over 5 minutes</span><strong>{result.event_gaps_over_5m}</strong></div>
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
      <p className="disclaimer">Strategy {result.strategy_key}@{result.strategy_version} · {result.venue} · {new Date(result.from_ts_ms).toLocaleString()} → {new Date(result.to_ts_ms).toLocaleString()}</p>
      <h4>Execution cost stress (cost-only; fills not recomputed)</h4>
      <div className="trace-table-wrap"><table className="trace-table"><thead><tr><th>Scenario</th><th>Cost multiplier</th><th>Fees</th><th>Slippage</th><th>Market impact</th><th>Estimated net P/L</th><th>Estimated return</th></tr></thead>
      <tbody>{result.execution_stress_scenarios.map(scenario=><tr key={scenario.name}><td>{scenario.name}</td><td>{scenario.cost_multiplier.toFixed(1)}×</td><td>{scenario.fees_paid.toFixed(4)}</td><td>{scenario.slippage_paid.toFixed(4)}</td><td>{scenario.market_impact_paid.toFixed(4)}</td><td>{scenario.estimated_net_pnl.toFixed(4)}</td><td>{scenario.estimated_return_pct.toFixed(3)}%</td></tr>)}</tbody></table></div>
      <div className="trace-table-wrap"><table className="trace-table"><thead><tr><th>Order</th><th>Decision / submission / fill</th><th>Action</th><th>Price</th><th>This fill / cumulative / target / remaining</th><th>Fee</th><th>Slippage</th><th>Impact (bps / cost)</th><th>Realized P/L</th><th>Equity</th><th>Reason</th></tr></thead>
      <tbody>{result.fills.map((fill,index)=><tr key={fill.order_id+"-"+fill.event_id+"-"+index}><td>{fill.order_id} · {fill.status}</td><td>{new Date(fill.decision_ts_ms).toLocaleTimeString()} / {new Date(fill.submitted_ts_ms).toLocaleTimeString()} / {new Date(fill.ts_ms).toLocaleTimeString()}</td><td>{fill.action}</td><td>{fill.price.toPrecision(8)}</td><td>{fill.quantity.toPrecision(6)} / {fill.filled_quantity.toPrecision(6)} / {fill.target_quantity.toPrecision(6)} / {fill.remaining_quantity.toPrecision(6)}</td><td>{fill.fee.toFixed(4)}</td><td>{fill.slippage_cost.toFixed(4)}</td><td>{fill.market_impact_bps.toFixed(3)} / {fill.market_impact_cost.toFixed(4)}</td><td>{fill.realized_pnl.toFixed(4)}</td><td>{fill.equity_after.toFixed(4)}</td><td>{fill.reason}</td></tr>)}</tbody></table></div>
      {result.unfilled_pending_order && <p className="disclaimer">Unfilled {result.unfilled_pending_order.status} {result.unfilled_pending_order.action.toUpperCase()} order {result.unfilled_pending_order.order_id} · filled {result.unfilled_pending_order.filled_quantity.toPrecision(6)} / {result.unfilled_pending_order.target_quantity?.toPrecision(6) ?? "not sized"} · remaining {result.unfilled_pending_order.remaining_quantity?.toPrecision(6) ?? "not sized"} · submitted {new Date(result.unfilled_pending_order.submitted_ts_ms).toLocaleString()}.</p>}
      <details className="trace-details"><summary>Replay assumptions and full result</summary><ul>{result.assumptions.map((item,index)=><li key={index}>{item}</li>)}</ul><pre>{JSON.stringify(result,null,2)}</pre></details>
    </>}
  </section>;
}

function InstrumentCard({ item, onOpen, action, live, mode, onSelectMode, algorithmId, algorithms, onSelectAlgorithm, social, onLike, onComments }: { item: Instrument; onOpen: () => void; action?: { label: string; onClick: () => void }; mode: "live" | "backtest"; onSelectMode: (mode: InstrumentMode) => void; algorithmId: string; algorithms: QoinAlgorithmCatalogue["algorithms"]; onSelectAlgorithm: (algorithmId: string) => void; live?: { state?: QoinMarketState; decision?: QoinVectorDecision; event?: QoinStreamUpdate["event"] }; social?: ExploreSocialState; onLike?: () => void; onComments?: () => void }) {
  const [page,setPage]=useState<0|1>(0);
  const [ledger,setLedger]=useState<QoinSetLedger|null>(null);
  const [ledgerStatus,setLedgerStatus]=useState<"idle"|"loading"|"loaded"|"unavailable">("idle");
  const touchStart=useRef<number|null>(null);
  const decision=live?.decision;
  const spreadGate=decision?.diagnostics?.spread_within_limit;
  const quoteFresh=decision?.diagnostics?.spread_fresh;
  const price=live?.state?.last_price;
  const sourceTime=decision?.input_event?.event_ts_ms;
  const algorithm=algorithms.find((candidate)=>candidate.algorithm_id===algorithmId&&candidate.status==="active");
  const contributors=(decision?.feature_trace||[]).filter((feature)=>feature.directional_contribution!=null).slice().sort((a,b)=>Math.abs(b.directional_contribution??0)-Math.abs(a.directional_contribution??0)).slice(0,3);
  const diagnostics=decision?.diagnostics;
  useEffect(()=>{
    if(page!==1||ledger||ledgerStatus==="loading"||ledgerStatus==="unavailable")return;
    let active=true;
    setLedgerStatus("loading");
    getQoinSetLedger(item.engineSymbol,1000).then((result)=>{if(active){setLedger(result);setLedgerStatus("loaded");}}).catch(()=>{if(active)setLedgerStatus("unavailable");});
  },[page,item.engineSymbol,ledger,ledgerStatus]);
  return <article className="instrument-card qoin-instrument-card"
    onPointerDown={(event)=>{if(event.pointerType!=="mouse"||event.button===0)touchStart.current=event.clientX;}}
    onPointerUp={(event)=>{const end=event.clientX;if(touchStart.current!=null&&Math.abs(end-touchStart.current)>38)setPage(end<touchStart.current?1:0);touchStart.current=null;}}
    onPointerCancel={()=>{touchStart.current=null;}}>
    <button className="card-main" onClick={onOpen} aria-label={`Open ${item.name} research`}>
      <span className="asset-mark" style={{background:item.color}}>{item.symbol.slice(0,1)}</span>
      <span className="asset-copy"><strong>{item.name}</strong><small>{item.symbol} <i>·</i> {item.market}</small></span>
      <span className="open-arrow" aria-hidden="true">↗</span>
    </button>
    <div className="qoin-card-meta">
      <span className="qoin-meta-chip">{item.market}</span>
      <span className="qoin-meta-chip">{item.venue}</span>
      <span className="qoin-meta-chip">{item.providerStatus||"Provider status unknown"}</span>
      <span className="qoin-meta-chip qoin-price-chip">PRICE · {price!=null?price.toLocaleString(undefined,{maximumFractionDigits:8}):"—"}</span>
    </div>
    <div className="qoin-card-pager" aria-live="polite">
      {page===0?<div className="qoin-model-page">
        <div className="qoin-model-heading"><span className="qoin-card-kicker">RESEARCH APPROACH</span><span className="qoin-signal-state">{decision?.action?.toUpperCase()||"WAITING FOR DATA"}</span></div>
        <h3 className="qoin-approach-name">Research overview</h3>
        <p className="qoin-approach-purpose">{algorithm?.description||"Examines the instrument’s observed market inputs. A published purpose for this approach is not currently available."}</p>
        <div className="qoin-model-primary"><strong>{decision?.action?.toUpperCase()||"NOT YET ASSESSED"}</strong><span>{decision?"Stored engine assessment · research only":"No stored assessment is available for this instrument."}</span></div>
        <p className="qoin-model-reason">{decision?.reason||"The engine has not returned an explanation for the current state. Do not infer a trading direction from missing data."}</p>
        <section className="qoin-card-evidence"><div className="qoin-card-section-title">What is influencing the assessment?</div>{contributors.length?contributors.map((feature)=><div className="qoin-card-contributor" key={feature.name}><span>{explainQoinFeature(feature.name)}</span><strong>{feature.directional_contribution?.toFixed(4)??"—"}</strong></div>):<p className="qoin-card-muted">Feature-level contributions are not available in the returned decision.</p>}</section>
        <CardContributionGraph decision={decision} algorithmId={algorithmId}/>
        <section className="qoin-card-risk"><div className="qoin-card-section-title">Risk and data checks</div>{diagnostics?<><div className="qoin-card-contributor"><span>Market spread</span><strong>{diagnostics.spread_within_limit==null?"Not reported":diagnostics.spread_within_limit?"Within limit":"Outside limit"}</strong></div><div className="qoin-card-contributor"><span>Input freshness</span><strong>{diagnostics.spread_fresh==null?"Not reported":diagnostics.spread_fresh?"Fresh":"Stale"}</strong></div><div className="qoin-card-contributor"><span>Signal alignment check</span><strong>{diagnostics.alignment_passed==null?"Not reported":diagnostics.alignment_passed?"Passed":"Not passed"}</strong></div></>:<p className="qoin-card-muted">Risk-gate details were not supplied for this assessment.</p>}</section>
        <small className="qoin-model-time">Risk checks · spread {spreadGate == null ? "not reported" : spreadGate ? "within limit" : "outside limit"} · quote freshness {quoteFresh == null ? "not reported" : quoteFresh ? "fresh" : "stale"}</small>
        <details className="qoin-technical-detail"><summary>Inspect technical values</summary><div className="qoin-model-feature-grid">{QOIN_FEATURE_NAMES.map((name)=> <div key={name} title={name.replaceAll("_"," ")}><small>{explainQoinFeature(name)}</small><strong>{decision?.features?.[name]?.toFixed(3)??"—"}</strong></div>)}</div><p className="qoin-model-time">Magnitude {decision?.magnitude?.toFixed(4)??"—"} · vector {decision?.decision_vector?.[0]?.toFixed(4)??"—"} / {decision?.decision_vector?.[1]?.toFixed(4)??"—"}</p></details>
        <small className="qoin-model-time">{decision?.strategy_version||"Strategy version unavailable"} · {sourceTime?new Date(sourceTime).toLocaleString():"No source event timestamp"}</small>
      </div>:<div className="qoin-model-page">
        <div className="qoin-model-heading"><span className="qoin-card-kicker">EVIDENCE & RELATIONS</span><span className="qoin-signal-state">{ledgerStatus==="loaded"?"EVIDENCE LOADED":ledgerStatus==="loading"?"LOADING":ledgerStatus==="unavailable"?"UNAVAILABLE":"ON DEMAND"}</span></div>
        {ledger?<><div className="qoin-model-stat-grid">
          <div><small>Event universe</small><strong>{ledger.universe_count}</strong></div>
          <div><small>Evidence sets</small><strong>{ledger.sets.length}</strong></div>
          <div><small>Relations</small><strong>{ledger.relations.length}</strong></div>
          <div><small>History</small><strong>{ledger.durable_history_complete===false?"Bounded":"Reported"}</strong></div>
        </div>
        <div className="qoin-model-set-bars">{ledger.sets.slice(0,5).map((set)=> <div key={set.set_id}><span>{set.label}</span><i><b style={{width:ledger.universe_count?Math.min(100,set.measure.counting_measure/ledger.universe_count*100)+"%":"0%"}}/></i><strong>{set.measure.counting_measure}</strong></div>)}</div>
        <small className="qoin-model-time">{ledger.universe_truncated?"Sample capped; measures cover returned evidence only.":"Set memberships are derived from persisted source-event IDs."}</small>
        </>:<div className="qoin-model-page"><p className="qoin-model-reason">{ledgerStatus==="loading"?"Loading persisted evidence and set measures…":ledgerStatus==="unavailable"?"V2 evidence is unavailable for this instrument.":"Swipe to load set and ledger evidence."}</p>{ledgerStatus==="unavailable"&&<button type="button" className="text-action" onClick={()=>setLedgerStatus("idle")}>Retry evidence load</button>}</div>}
      </div>}
    </div>
    <div className="qoin-card-footer">
      <div className="qoin-page-dots" role="group" aria-label="Research model pages">
        <button type="button" aria-label="Show vector research details" aria-pressed={page===0} className={page===0?"active":""} onClick={()=>setPage(0)}/>
        <button type="button" aria-label="Show evidence and relations details" aria-pressed={page===1} className={page===1?"active":""} onClick={()=>setPage(1)}/>
      </div>
      <span>SWIPE · RESEARCH DETAILS</span>
      <div className="qoin-mode-switch" role="group" aria-label={`${item.name} research mode`}>
        <button type="button" aria-pressed={mode==="live"} className={mode==="live"?"active":""} onClick={()=>onSelectMode("live")}>Live</button>
        <button type="button" aria-pressed={mode==="backtest"} className={mode==="backtest"?"active":""} onClick={()=>onSelectMode("backtest")}>Backtest</button>
      </div>
      <label className="qoin-algorithm-picker"><span>ALGORITHM</span><select aria-label={`${item.name} algorithm`} value={algorithmId} onChange={(event)=>onSelectAlgorithm(event.target.value)} onPointerDown={(event)=>event.stopPropagation()} onClick={(event)=>event.stopPropagation()}>
        {algorithms.filter((algorithm)=>algorithm.status==="active" && (algorithm.algorithm_id==="qoin-vector-baseline" || algorithm.algorithm_id==="qoin-measure-ledger-v2")).map((algorithm)=><option key={algorithm.algorithm_id+":"+algorithm.version} value={algorithm.algorithm_id}>{algorithm.algorithm_id==="qoin-measure-ledger-v2"?"V2 · Measure + Ledger":"V1 · Vector"}</option>)}
      </select></label>
      <button type="button" className="qoin-mechanics-action" onClick={onOpen}>Inspect mechanics <span aria-hidden="true">↗</span></button>
      {action&&<button className="text-action" onClick={action.onClick}>{action.label}</button>}
    </div>
    {social&&onLike&&onComments?<div className="qoin-explore-social"><button type="button" className={social.liked?"liked":""} aria-pressed={social.liked} onClick={onLike}>♥ {social.liked?"Liked":"Like"}</button><button type="button" onClick={onComments}>Comments <span className="qoin-social-count">{social.comments.length}</span></button></div>:null}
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
] as const;

function BrokerCollectionPanel() {
  const [directory,setDirectory]=useState<Array<{id:string;name:string;category:string;status:string;detail:string;selectable:boolean}>>([...BROKER_DIRECTORY_PREVIEW]);
  const [selected,setSelected]=useState<string[]>([]);
  const [capital,setCapital]=useState("100");
  const [currency,setCurrency]=useState("USD");
  const [ready,setReady]=useState(false);
  const [readiness,setReadiness]=useState<{selected_count:number;execution_ready_count:number;connected_account_count:number;configured_environment_provider_count?:number;can_submit:boolean;dispatch_enabled:boolean;message:string;blockers:string[]}|null>(null);
  useEffect(()=>{
    let active=true;
    void getQoinBrokerCatalogue().then((catalogue)=>{if(active)setDirectory(catalogue.items.map((broker)=>({id:broker.id,name:broker.name,category:broker.provider_kind==="exchange"?"Crypto exchange":"Forex broker",status:broker.execution_status,detail:broker.note,selectable:broker.selectable})));}).catch(()=>undefined);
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
    <div className="coverage-heading"><div><p className="eyebrow">EXECUTION VENUES</p><h3>Broker collection</h3><p>Select providers for Qoin’s execution-readiness check. Users authenticate only with Firebase; broker credentials are provisioned by the operator and never entered here.</p></div><span className="coverage-status">{selected.length} SELECTED · MAX 20</span></div>
    <div className="broker-directory-grid">{directory.map((broker)=><article className="broker-directory-card" key={broker.id}>
      <div className="broker-directory-top"><span className="broker-logo-mark">{broker.name.split(" ").map((part)=>part[0]).join("").slice(0,3)}</span><span className={"broker-status "+broker.status}>{broker.status.replaceAll("_"," ")}</span></div>
      <h3>{broker.name}</h3><p className="broker-market-label">{broker.category}</p><p className="broker-detail">{broker.detail}</p>
      <div className="broker-card-footer"><span>{broker.selectable?"Preference can be selected":"Not execution eligible"}</span>
        {broker.selectable?<button type="button" className={selected.includes(broker.id)?"broker-select selected":"broker-select"} aria-pressed={selected.includes(broker.id)} onClick={()=>toggle(broker.id)}>{selected.includes(broker.id)?"Selected":"Select"}</button>:<span aria-label="Unavailable for execution">—</span>}
      </div>
    </article>)}</div>
    <div className="broker-allocation-panel">
      <div role="status" aria-live="polite"><strong>Trade connection status:</strong> {readiness?`${readiness.connected_account_count} user accounts mapped · ${readiness.configured_environment_provider_count??0} broker providers configured by operator · ${readiness.execution_ready_count}/${readiness.selected_count} execution-ready · ${readiness.dispatch_enabled?"dispatch enabled":"dispatch blocked"}`:"Checking selected providers…"}<p>{readiness?.message||"Waiting for broker readiness API."}</p>{readiness?.blockers?.map((item)=><small key={item}>{item} </small>)}</div>
      <div className="broker-allocation-copy"><p className="eyebrow">ROUTING POLICY</p><h3>Equal shares across every selected account</h3><p>Each of the N selected accounts receives a target of exactly 1/N of the parent notional. The complete multi-account plan is blocked if any selected account is not execution-ready, healthy, above its instrument minimums, within margin, or approved by aggregate risk checks. Quantity-step rounding residual remains unallocated. Qoin never silently consolidates, skips a selected account, or redistributes another account’s share. This is a planning preview; live dispatch remains disabled.</p></div>
      <div className="broker-allocation-controls"><label htmlFor="qoin-allocation-currency">Portfolio currency</label><select id="qoin-allocation-currency" value={currency} onChange={(event)=>setCurrency(event.target.value)}><option>USD</option><option>EUR</option><option>GBP</option><option>KES</option><option>USDT</option></select><label htmlFor="qoin-allocation-capital">Portfolio notional · {currency}</label><input id="qoin-allocation-capital" inputMode="decimal" value={capital} onChange={(event)=>setCapital(event.target.value)} aria-invalid={!valid}/><div className="broker-allocation-result"><span>Selected venue preferences</span><strong>{selected.length}</strong><span>Illustrative equal-split target per selected venue · {currency}</span><strong>{perAccount==null?"—":perAccount.toLocaleString(undefined,{maximumFractionDigits:2})}</strong></div></div>
      <p className="broker-allocation-footnote">{selected.length===0?"Select a provider to save a connection preference. No broker accounts are connected yet.":selected.length===1?"One venue preference selected. Account linking and backend eligibility checks are still required.":"Equal target is calculated before broker quantity-step rounding. The backend must reject the complete plan if any selected account fails minimums, margin, risk or readiness checks."} Every selected account must pass the same readiness, sizing, margin and aggregate-risk checks before a complete equal-share plan can proceed; a failed target blocks the whole plan and its share is never reassigned. Signed-in broker preferences are saved to the user profile; the selected provider IDs are also sent to the backend readiness API. This is not an order submission.</p>
    </div>
  </section>;
}

function OperatingCyclePanel({ authenticated, accountKey, onRequireAuth }: { authenticated: boolean; accountKey: string; onRequireAuth: () => void }) {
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
  const [tab, setTab] = useState<Tab>("Explore");
  const [firebaseUser, setFirebaseUser] = useState<User | null>(null);
  const [avatarUrl, setAvatarUrl] = useState<string | null>(null);
  const [accountOpen, setAccountOpen] = useState(false);
  const [profileOpen, setProfileOpen] = useState(false);
  const [accountPage, setAccountPage] = useState<"profile" | "notifications" | null>(null);
  const [authError, setAuthError] = useState("");
  const [authBusy, setAuthBusy] = useState(false);
  const avatarInputRef = useRef<HTMLInputElement>(null);
  const archivedSymbolsRef = useRef<string[] | null>(null);
  const pendingArchiveActionRef = useRef<{ symbol: string; archived: boolean } | null>(null);
  const pendingInstrumentRef = useRef<Instrument | null>(null);
  const pendingCardModeRef = useRef<{ symbol: string; mode: InstrumentMode } | null>(null);
  const pendingAlgorithmRef = useRef<{ symbol: string; algorithmId: string } | null>(null);
  const pendingAccountPageRef = useRef<"profile" | "notifications" | null>(null);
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
  const [query, setQuery] = useState("");
  const [market, setMarket] = useState("All");
  const [venueFilter, setVenueFilter] = useState("All exchanges");
  const [quoteCurrencyFilter, setQuoteCurrencyFilter] = useState("All quote currencies");
  const [health, setHealth] = useState<QoinHealth | null>(null);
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
  const [registryError, setRegistryError] = useState("");
  const [vectorHistory, setVectorHistory] = useState<QoinVectorHistory[]>([]);
  const [rawEvents, setRawEvents] = useState<QoinMarketEvent[]>([]);
  const [setLedger, setSetLedger] = useState<QoinSetLedger | null>(null);
  const [setLedgerStatus, setSetLedgerStatus] = useState("Waiting for instrument selection…");
  const [showRawEvents, setShowRawEvents] = useState(true);
  const [liveBySymbol, setLiveBySymbol] = useState<Record<string, { state?: QoinMarketState; decision?: QoinVectorDecision; event?: QoinStreamUpdate["event"] }>>({});
  const [marketState, setMarketState] = useState<QoinMarketState | null>(null);
  const [marketVector, setMarketVector] = useState<QoinMarketVectorResponse | null>(null);
  const [streamStatus, setStreamStatus] = useState("disconnected");
  const [lastEvent, setLastEvent] = useState<QoinStreamUpdate["event"] | null>(null);
  const [news, setNews] = useState<QoinNewsItem[]>([]);
  const [newsStatus, setNewsStatus] = useState("loading");
  const [newsCategory, setNewsCategory] = useState("general");
  const [macroEvents, setMacroEvents] = useState<QoinMacroEvent[]>([]);
  const [calendarStatus, setCalendarStatus] = useState("loading");
  const [notifications, setNotifications] = useState<QoinNotification[]>([]);
  const [notificationPreferences, setNotificationPreferences] = useState<QoinNotificationPreferences | null>(null);
  const [notificationPreferencesStatus, setNotificationPreferencesStatus] = useState("loading");
  const [notificationsOpen, setNotificationsOpen] = useState(false);
  const [pushStatus, setPushStatus] = useState("");
  const previousActionRef = useRef<Record<string, string>>({});
  const notifiedEventIdsRef = useRef<Set<string>>(new Set());
  useEffect(() => {
    let generation = 0;
    try {
      return subscribeQoinAuth((user) => {
        const requestGeneration = ++generation;
        setFirebaseUser(user);
        setAvatarUrl(null);
        archivedSymbolsRef.current = null;
        if (!user) {
          setInstruments((items) => items.map((item) => ({ ...item, archived: false })));
          return;
        }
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
          if (pendingPage) { pendingAccountPageRef.current = null; setAccountPage(pendingPage); }
          if (pendingAction && nextSymbols !== symbols) {
            void saveQoinArchivedSymbols(nextSymbols).catch((error) => setAuthError(error instanceof Error ? error.message : "Could not save your archive."));
          }
        }).catch((error) => {
          if (requestGeneration === generation) setAuthError(error instanceof Error ? error.message : "Could not load your archive.");
        });
      });
    } catch {
      setFirebaseUser(null);
      setAuthError("Firebase is not configured. Add the VITE_FIREBASE_* values before signing in.");
      return undefined;
    }
  }, []);
  useEffect(() => {
    if (!firebaseUser) { setNotifications([]); return; }
    let active = true;
    void getQoinNotifications().then((result) => {
      if (active) setNotifications(result.notifications);
    }).catch(() => { /* Keep the live local notification stream available during API outages. */ });
    return () => { active = false; };
  }, [firebaseUser?.uid]);
  useEffect(() => {
    if (!firebaseUser) { setNotificationPreferences(null); setNotificationPreferencesStatus("Sign in to manage alert preferences."); return; }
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
  }, [firebaseUser?.uid]);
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

  function requireAuthentication(_reason = "Sign in to access this private Qoin feature.") { setAccountOpen(false); setAuthError(""); if (!authBusy) void submitGoogleAuthentication(); }
  function openAccountPage(page: "profile" | "notifications") {
    if (!firebaseUser) { pendingAccountPageRef.current = page; requireAuthentication(page === "profile" ? "Sign in to view and manage your Qoin profile." : "Sign in to view private research notifications."); return; }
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
    if(!firebaseUser){pendingAlgorithmRef.current={symbol:item.symbol,algorithmId};requireAuthentication("Sign in to save this research approach as your personal default.");return;}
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
    if (!firebaseUser || !pendingAlgorithmRef.current) return;
    const pending = pendingAlgorithmRef.current;
    const item = instruments.find((candidate) => candidate.symbol === pending.symbol);
    const algorithmReady = catalogue?.algorithms.some((candidate) => candidate.algorithm_id === pending.algorithmId && candidate.status === "active");
    if (!item || !algorithmReady) return;
    pendingAlgorithmRef.current = null;
    void selectCardAlgorithm(item, pending.algorithmId);
  }, [firebaseUser?.uid, instruments, catalogue?.algorithms]);

  function openInstrument(item: Instrument) {
    setMechanicsTab("vector");
    navigateToInstrument(item, cardModeBySymbol[item.symbol] || "live");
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
    const item = instruments.find((candidate) => instrumentSlug(candidate.symbol) === slug);
    if (!item) return;
    const mode: InstrumentMode = match[2] === "backtest" ? "backtest" : "live";
    rememberCardMode(item.symbol, mode);
    setSelected((current) => current?.symbol === item.symbol ? current : item);
  }, [routePath, instruments, firebaseUser]);
  async function submitGoogleAuthentication() {
    setAuthError("");
    setAuthBusy(true);
    try {
      await signInQoinWithGoogle();
      setAccountOpen(false);
    } catch (error) {
      const code = error && typeof error === "object" && "code" in error ? String(error.code) : "";
      setAuthError(code === "auth/unauthorized-domain"
        ? "This domain is not authorized for Google sign-in. Add qoiny.netlify.app to Firebase Authentication → Settings → Authorized domains."
        : error instanceof Error ? error.message : "Google sign-in failed. Please try again.");
    } finally {
      setAuthBusy(false);
    }
  }
  function openAvatarPicker() {
    if (!firebaseUser) { requireAuthentication("Sign in to change your profile photo."); return; }
    avatarInputRef.current?.click();
  }

  async function changeAvatar(event: ChangeEvent<HTMLInputElement>) {
    const file = event.target.files?.[0]; if (!file) return;
    try { const url = await uploadQoinAvatar(file); setAvatarUrl(url); setAuthError(""); }
    catch (error) { setAuthError(error instanceof Error ? error.message : "Avatar upload failed."); }
    finally { event.target.value = ""; }
  }
  const unreadNotifications = notifications.filter((item) => !item.read).length;
  async function enablePushNotifications() {
    try {
      const token = await requestQoinWebPushToken();
      if (!token) { setPushStatus("Permission was not granted or web push is unsupported."); return; }
      await registerQoinPushToken(token, "web");
      setPushStatus("Browser push notifications are enabled for this account.");
    } catch (error) {
      setPushStatus(error instanceof Error ? error.message : "Could not enable browser push notifications.");
    }
  }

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

  useEffect(() => { getQoinHealth().then(setHealth).catch(() => setHealth(null)); getQoinStrategy().then(setStrategy).catch(() => setStrategy(null)); }, []);
  useEffect(() => { let active = true; getQoinAlgorithmCatalogue().then((data) => { if (active) { setCatalogue(data); setCatalogueStatus("loaded"); } }).catch(() => { if (active) setCatalogueStatus("unavailable"); }); return () => { active = false; }; }, []);
  useEffect(() => {
    let active=true;
    if(!firebaseUser){setAlgorithmBySymbol({});setAlgorithmDecisions({});return;}
    setAlgorithmBySymbol({});setAlgorithmDecisions({});
    getQoinAlgorithmSelections().then(({items})=>{if(active)setAlgorithmBySymbol(Object.fromEntries(items.map((item)=>[item.symbol,item.algorithm_id==="qoin-flow-momentum"?"qoin-vector-baseline":item.algorithm_id])));})
      .catch((error:unknown)=>{if(active)setAuthError(error instanceof Error?error.message:"Could not load algorithm selections.");});
    return()=>{active=false;};
  },[firebaseUser?.uid]);
  useEffect(()=>{
    if(!firebaseUser||!instruments.length){setAlgorithmDecisions({});return;}
    let active=true;
    const load=()=>{void Promise.all(instruments.map(async(item)=>{
      try{return [item.engineSymbol.toUpperCase(),await getQoinAlgorithmDecision(item.engineSymbol)] as const;}
      catch{return null;}
    })).then((results)=>{if(active)setAlgorithmDecisions((current)=>({...current,...Object.fromEntries(results.filter((entry):entry is NonNullable<typeof entry>=>entry!==null))}));});};
    load();const timer=window.setInterval(load,10000);
    return()=>{active=false;window.clearInterval(timer);};
  },[firebaseUser?.uid,instruments,algorithmBySymbol]);
  useEffect(() => {
    let active = true;
    getQoinInstruments().then(({ items }) => {
      if (!active) return;
      const colors = ["#e6a23c", "#6477df", "#8b72e8", "#4d91d8", "#76a85a", "#8895a7"];
      const canonicalItems = items.filter((item): item is typeof item & { venue_id: string } =>
        typeof item.venue_id === "string" && item.venue_id.trim().length > 0);
      const missingVenueCount = items.length - canonicalItems.length;
      setRegistryError(missingVenueCount ? `${missingVenueCount} registry entries were excluded because they lack a canonical venue ID.` : "");
      setInstruments(canonicalItems.map((item, index) => ({
        symbol: item.symbol, engineSymbol: item.engine_symbol, name: item.name,
        market: item.asset_class, description: item.description, venue: item.venue, engineVenue: item.venue_id,
        provider: item.provider, providerStatus: item.provider_status, quoteCurrency: item.quote_currency || undefined,
        archived: archivedSymbolsRef.current?.includes(item.symbol) ?? false, color: colors[index % colors.length],
      })));
    }).catch((error: unknown) => { if (active) setRegistryError(error instanceof Error ? error.message : "Instrument registry unavailable. No local instruments are substituted."); });
    return () => { active = false; };
  }, []);
  useEffect(() => {
    let active = true;
    const load = () => {
      setNewsStatus("loading");
      getQoinNews(newsCategory).then((result) => {
        if (!active) return;
        setNews(result.items);
        setNewsStatus(result.status === "ok" ? "connected" : result.message || result.status);
      }).catch((error: unknown) => {
        if (active) setNewsStatus(error instanceof Error ? error.message : "News provider unavailable");
      });
    };
    load();
    const timer = setInterval(load, 5 * 60 * 1000);
    return () => { active = false; clearInterval(timer); };
  }, [newsCategory]);

  useEffect(() => {
    let active = true;
    const load = () => getQoinCalendar().then((result) => {
      if (!active) return;
      setMacroEvents(result.items);
      setCalendarStatus(result.status === "ok" ? "connected" : result.message || result.status);
    }).catch((error: unknown) => { if (active) setCalendarStatus(error instanceof Error ? error.message : "Calendar provider unavailable"); });
    load();
    const timer = setInterval(load, 15 * 60 * 1000);
    return () => { active = false; clearInterval(timer); };
  }, []);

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
    (firebaseUser ? getQoinAlgorithmDecision(selected.engineSymbol, selected.engineVenue) : getInstrumentVector(selected.engineSymbol, selected.engineVenue)).then((result) => {
      if (!current) return;
      if (result.action || result.decision_vector) {
        setVector(result);
        setLiveBySymbol((current) => ({ ...current, [selected.engineSymbol.toUpperCase()]: { ...current[selected.engineSymbol.toUpperCase()], decision: result } }));
      } else {
        setVectorError(result.reason || "No persisted engine vector exists for this instrument yet.");
      }
    }).catch((error: unknown) => {
      if (current) setVectorError(error instanceof Error ? error.message : "Engine vector is unavailable.");
    }).finally(() => {
      if (current) setVectorLoading(false);
    });
    return () => { current = false; };
  }, [selected?.engineSymbol, selectedAlgorithmId, firebaseUser?.uid]);


  useEffect(() => {
    if (!selected) { setVectorHistory([]); setRawEvents([]); setSetLedger(null); setSetLedgerStatus("Waiting for instrument selection…"); setMarketState(null); setLastEvent(null); return; }
    let active = true;
    setVectorHistory([]);
    setRawEvents([]);
    setSetLedger(null);
    setSetLedgerStatus("Loading derived set memberships and temporal relations…");
    getQoinMarketState(selected.engineSymbol, selected.engineVenue).then((state) => { if (active) setMarketState(state); }).catch(() => undefined);
    setMarketVector(null);
    getQoinMarketVector(selected.engineSymbol, selected.engineVenue).then((value) => { if (active) setMarketVector(value); }).catch(() => undefined);
    getQoinSetLedger(selected.engineSymbol, 1000, selected.engineVenue).then((result) => { if (active) { setSetLedger(result); setSetLedgerStatus("Loaded"); } }).catch((error: unknown) => { if (active) setSetLedgerStatus(error instanceof Error ? error.message : "Set ledger unavailable."); });
    if (selectedAlgorithmId==="qoin-vector-baseline") getInstrumentVectorHistory(selected.engineSymbol, 500, selected.engineVenue).then((result) => { if (active) setVectorHistory(result.items); }).catch(() => undefined); else setVectorHistory([]);
    getQoinEvents(selected.engineSymbol, 1000, selected.engineVenue).then((result) => { if (active) { setRawEvents(result.items.slice().reverse()); const latest = result.items[result.items.length - 1]; setLastEvent(latest ? { event_id: latest.event_id, venue: latest.venue, symbol: latest.symbol, event_type: latest.event_type, ts_ms: latest.ts_ms, price: latest.price, size: latest.size, side: latest.side, bid: latest.bid, ask: latest.ask, bid_size: latest.bid_size, ask_size: latest.ask_size, funding_rate: latest.funding_rate, open_interest: latest.open_interest, liquidation_side: latest.liquidation_side } : null); } }).catch(() => undefined);
    return () => { active = false; };
  }, [selected?.engineSymbol, selectedAlgorithmId]);

  useEffect(() => {
    const symbols = instruments.map((item) => item.engineSymbol);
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
        if (active) setSetLedgerStatus(error instanceof Error ? "Refresh failed · " + error.message : "Set ledger refresh failed");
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
          if (update.market_vector) setMarketVector(update.market_vector);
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
          }).catch((error: unknown) => {
            if (active) setSetLedgerStatus(error instanceof Error ? "Resynchronization failed · " + error.message : "Resynchronization failed");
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
  const decisionStrategy = strategy;
  const availableVenues = useMemo(() => [...new Set(instruments.map((item) => item.venue).filter(Boolean))].sort((a, b) => a.localeCompare(b)), [instruments]);
  const availableQuoteCurrencies = useMemo(() => [...new Set(instruments.map((item) => item.quoteCurrency).filter((value): value is string => Boolean(value)))].sort((a, b) => a.localeCompare(b)), [instruments]);
  const discovered = useMemo(() => instruments.filter((item) => !item.archived && (market === "All" || item.market === market) && (venueFilter === "All exchanges" || item.venue === venueFilter) && (quoteCurrencyFilter === "All quote currencies" || item.quoteCurrency === quoteCurrencyFilter) && `${item.name} ${item.symbol} ${item.venue} ${item.quoteCurrency || ""}`.toLowerCase().includes(query.toLowerCase())), [instruments, market, venueFilter, quoteCurrencyFilter, query]);

  function toggleExploreLike(id:string){setExploreSocial(current=>({...current,[id]:{liked:!current[id]?.liked,comments:current[id]?.comments||[]}}))}
  function openExploreComments(id:string,symbol:string,name:string){setCommentsTarget({id,symbol,name});setCommentDraft("")}
  function submitExploreComment(){if(!commentsTarget||!commentDraft.trim())return;const comment:ExploreComment={id:"comment-"+Date.now(),author:firebaseUser?.displayName||firebaseUser?.email?.split("@")[0]||"Guest",body:commentDraft.trim(),createdAt:Date.now()};setExploreSocial(current=>({...current,[commentsTarget.id]:{liked:current[commentsTarget.id]?.liked||false,comments:[...(current[commentsTarget.id]?.comments||[]),comment]}}));setCommentDraft("")}

  function toggleArchive(symbol: string) {
    const target = instruments.find((item) => item.symbol === symbol);
    if (!target) return;
    if (!firebaseUser) {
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
    void saveQoinArchivedSymbols(nextSymbols).catch((error) => {
      if (archivedSymbolsRef.current === nextSymbols) {
        archivedSymbolsRef.current = previousSymbols;
        setInstruments((items) => items.map((item) => ({ ...item, archived: previousSymbols.includes(item.symbol) })));
        setSelected((current) => current?.symbol === symbol ? { ...current, archived: target.archived } : current);
      }
      setAuthError(error instanceof Error ? error.message : "Could not save your archive.");
    });
  }

  return (
    <div className="qoin-shell">
      <header className="topbar">
        <a className="brand" href="/" aria-label="Qoin home"><span className="brand-mark">q</span><span>Qoin</span></a>
        <nav className="desktop-header-navigation" aria-label="Primary navigation">
          <button type="button" className={tab === "Archive" ? "desktop-header-nav-item active" : "desktop-header-nav-item"} aria-current={tab === "Archive" ? "page" : undefined} onClick={() => { setAccountPage(null); setTab("Archive"); closeInstrument(); }}>Archive</button>
          <button type="button" className={tab === "Explore" ? "desktop-header-nav-item active" : "desktop-header-nav-item"} aria-current={tab === "Explore" ? "page" : undefined} onClick={() => { setAccountPage(null); setTab("Explore"); closeInstrument(); }}>Explore</button>
        </nav>
        <button type="button" className="mobile-header-menu" aria-label="Open menu" aria-haspopup="menu" aria-expanded={accountOpen} onClick={() => setAccountOpen((value) => !value)}><span aria-hidden="true">☰</span></button>
        <div className="topbar-right"><button className="avatar" aria-label="Account menu" aria-expanded={accountOpen} onClick={() => setAccountOpen((value) => !value)}>{(avatarUrl || firebaseUser?.photoURL) ? <img src={avatarUrl || firebaseUser?.photoURL || ""} alt="" /> : (firebaseUser?.displayName || firebaseUser?.email || "Q").slice(0,1).toUpperCase()}</button></div>
        {accountOpen && <section className="account-menu" aria-label="Account menu">
          <div className="account-identity"><strong>{firebaseUser?.displayName || firebaseUser?.email || "Guest"}</strong><small>{firebaseUser ? "Signed in with Google" : "Not signed in"}</small></div>
          <button onClick={() => { setAccountOpen(false); setAccountPage(null); setTab("Archive"); closeInstrument(); }}>Archive</button>
          <button onClick={() => { setAccountOpen(false); setAccountPage(null); setTab("Explore"); closeInstrument(); }}>Explore</button>
          {firebaseUser ? <>
            <button onClick={() => openAccountPage("profile")}>Profile</button>
            <button onClick={() => openAccountPage("notifications")}>Notifications <span>{unreadNotifications ? unreadNotifications : ""}</span></button>
            <button onClick={openAvatarPicker}>Change profile picture</button>
            <button onClick={() => { void signOutQoinUser().then(() => { setAccountOpen(false); setProfileOpen(false); setNotificationsOpen(false); setAuthError(""); }).catch((error: unknown) => setAuthError(error instanceof Error ? error.message : "Sign out failed. Try again.")); }}>Sign out</button>
          </> : <>
            <button onClick={() => openAccountPage("profile")}>Profile</button>
            <button onClick={() => requireAuthentication("Sign in to access your Qoin account.")}>Sign in with Google</button>
          </>}
        </section>}
        <input ref={avatarInputRef} className="visually-hidden" type="file" accept="image/jpeg,image/png,image/webp" onChange={changeAvatar} />
        {profileOpen && firebaseUser && <section className="account-menu profile-menu"><div className="account-identity"><strong>{firebaseUser.displayName || "Profile"}</strong><small>{firebaseUser.email}</small><small>{firebaseUser.uid}</small></div><button onClick={() => { setProfileOpen(false); setAccountOpen(false); }}>Close</button></section>}
        {notificationsOpen && <section className="notification-panel" aria-label="Notification centre">
          <div className="notification-panel-heading"><div><strong>Notifications</strong><small>{unreadNotifications} unread · live engine events</small></div><button onClick={() => { const unread = notifications.filter((item) => !item.read); const persisted = unread.every((item) => /^[a-f0-9]{24}$/i.test(item.id)); void markQoinNotificationsRead(persisted ? unread.map((item) => item.id) : undefined).catch(() => {}); setNotifications((current) => current.map((item) => ({ ...item, read: true }))); }}>Mark read</button></div>
          <button className="notification-permission" onClick={() => void enablePushNotifications()}>Enable push notifications</button>{pushStatus ? <p className="notification-empty">{pushStatus}</p> : null}
          <div className="notification-list">{notifications.length ? notifications.map((item) => <article className={"notification-item " + (item.read ? "is-read" : "")} key={item.id}><div className="notification-item-top"><span>{item.kind.toUpperCase()} · {item.symbol}</span><time>{new Date(item.createdAt).toLocaleTimeString()}</time></div><strong>{item.title}</strong><p>{item.body}</p><details><summary>Inspect trigger payload</summary><pre>{item.details}</pre></details></article>) : <p className="notification-empty">No alerts yet. Signal transitions and liquidation events from the live stream will appear here.</p>}</div>
        </section>}
      </header>
      {authError && <div className="auth-inline-error" role="alert"><span>{authError}</span><button type="button" aria-label="Dismiss message" onClick={() => setAuthError("")}>×</button></div>}
      <div className={"workspace qoin-workspace " + (selected ? "research-route-active" : "")}>
      <aside className="desktop-profile-sidebar" aria-label="Profile">
        <button className="desktop-sidebar-profile profile-surface" onClick={() => openAccountPage("profile")} aria-label="Open profile">
          <span className="desktop-profile-avatar">
            {(avatarUrl || firebaseUser?.photoURL) ? <img src={avatarUrl || firebaseUser?.photoURL || ""} alt="" /> : (firebaseUser?.displayName || firebaseUser?.email || "Q").slice(0,1).toUpperCase()}
          </span>
          <strong>{firebaseUser?.displayName || firebaseUser?.email?.split("@")[0] || "Q"}</strong>
        </button>
      </aside>

        {accountPage ? (accountPage === "profile" ? <main className="qoin-account-page">
        <div className="account-page-heading"><div><p className="eyebrow">YOUR ACCOUNT</p><h1>Profile</h1><p>Manage your identity and account security.</p></div><button className="secondary-button" onClick={() => setAccountPage(null)}>Back to research</button></div>
        <section className="account-page-card">
          <div className="account-page-identity">
            <div className="account-page-avatar">{(avatarUrl || firebaseUser?.photoURL) ? <img src={avatarUrl || firebaseUser?.photoURL || ""} alt="" /> : (firebaseUser?.displayName || firebaseUser?.email || "Q").slice(0,1).toUpperCase()}</div>
            <div><h2>{firebaseUser?.displayName || "Qoin user"}</h2><p>{firebaseUser?.email || "Email unavailable"}</p><span>Authenticated with Google</span></div>
          </div>
          <div className="account-page-actions"><button className="secondary-button" onClick={openAvatarPicker}>Change profile picture</button><button className="secondary-button" onClick={() => { void signOutQoinUser().then(() => { setAccountPage(null); setAuthError(""); }).catch((error: unknown) => setAuthError(error instanceof Error ? error.message : "Sign out failed. Try again.")); }}>Sign out</button></div>
        </section>
         <DemoProfileSummary />
        <section className="account-page-card"><p className="eyebrow">PRIVACY</p><h2>Your research stays yours</h2><p>Saved instruments and account-specific research selections are associated with your authenticated Qoin account.</p><button className="secondary-button" onClick={()=>{setAccountPage(null);setTab("Archive");}}>Open your Archive</button></section>
        <section className="account-page-card"><p className="eyebrow">PREFERENCES</p><h2>Research and notification preferences</h2><p>Choose which account alerts Qoin should send. These settings are saved to your account.</p>
          {notificationPreferences ? <div className="account-preference-list">
            {([["market_alerts","Market research updates","Changes affecting instruments in your Archive"],["security_alerts","Security alerts","Important account and access events"],["system_alerts","System updates","Service availability and platform notices"]] as Array<[keyof QoinNotificationPreferences,string,string]>).map(([key,label,description])=><label className="account-preference-row" key={key}><span><strong>{label}</strong><small>{description}</small></span><input type="checkbox" checked={notificationPreferences[key]} onChange={(event)=>void changeNotificationPreference(key,event.target.checked)} /></label>)}
          </div> : <p className="account-page-status">{notificationPreferencesStatus}</p>}
          {notificationPreferences ? <p className="account-page-status">{notificationPreferencesStatus}</p> : null}
        </section>
      </main> : <main className="qoin-account-page">
        <div className="account-page-heading"><div><p className="eyebrow">YOUR ACCOUNT</p><h1>Notifications</h1><p>Research updates and important system events.</p></div><div className="account-page-actions"><button className="secondary-button" onClick={() => setAccountPage(null)}>Back to research</button><button className="primary-button" onClick={() => { const unread = notifications.filter((item) => !item.read); const persisted = unread.every((item) => /^[a-f0-9]{24}$/i.test(item.id)); void markQoinNotificationsRead(persisted ? unread.map((item) => item.id) : undefined).catch(() => {}); setNotifications((current) => current.map((item) => ({ ...item, read: true }))); }}>Mark all read</button></div></div>
        <section className="account-page-card">
          <div className="row"><div><h2>Notification centre</h2><p>{unreadNotifications} unread · live engine events</p></div><button className="secondary-button" onClick={() => void enablePushNotifications()}>Enable push</button></div>
          {pushStatus ? <p className="account-page-status">{pushStatus}</p> : null}
          <div className="account-notification-list">{notifications.length ? notifications.map((item) => <article className={"account-notification-item " + (item.read ? "is-read" : "")} key={item.id}>
            <div className="account-notification-meta"><span>{item.kind.toUpperCase()} · {item.symbol}</span><time>{new Date(item.createdAt).toLocaleString()}</time></div><h3>{item.title}</h3><p>{item.body}</p><details><summary>Inspect event details</summary><pre>{item.details}</pre></details>
          </article>) : <div className="empty-state"><strong>No notifications yet.</strong><p>Research updates and important events will appear here when available.</p></div>}</div>
        </section>
      </main>) : <main className="home-columns qoin-home-columns" aria-label="Qoin workspace">
          <section className={`home-column archive-column ${tab === "Archive" ? "mobile-tab-active" : "mobile-tab-hidden"}`} aria-label="Archive">
            <section className="content-section">
                      {archived.length ? <div className="archive-workspace">
                        <div className="instrument-grid">{archived.map((item) => <InstrumentCard key={item.symbol} item={item} onOpen={() => openInstrument(item)} mode={cardModeBySymbol[item.symbol] || "live"} onSelectMode={(nextMode) => switchInstrumentMode(item, nextMode)} algorithmId={algorithmBySymbol[item.engineSymbol] || "qoin-vector-baseline"} algorithms={catalogue?.algorithms || []} onSelectAlgorithm={(algorithmId)=>void selectCardAlgorithm(item,algorithmId)} live={{...liveBySymbol[item.engineSymbol.toUpperCase()],decision:algorithmDecisions[item.engineSymbol.toUpperCase()] || liveBySymbol[item.engineSymbol.toUpperCase()]?.decision}} />)}</div>
                        <aside className="archive-market-sidebar" aria-label="Market pulse">
                          <div className="market-pulse-panel">
                            <div className="market-pulse-heading"><strong>Market pulse</strong><span>OBSERVED DATA</span></div>
                            <p className="market-pulse-copy">Latest provider observations for instruments in your Archive.</p>
                            {archived.slice(0, 5).map((item) => {
                              const snapshot = liveBySymbol[item.engineSymbol.toUpperCase()];
                              return <div className="market-pulse-row" key={item.symbol}>
                                <span><strong>{item.symbol}</strong><small>{item.name}</small></span>
                                <span><strong>{snapshot?.state?.last_price != null ? snapshot.state.last_price.toLocaleString(undefined,{maximumFractionDigits:8}) : "—"}</strong><small>{snapshot?.decision?.action?.toUpperCase() || "NO LIVE DATA"}</small></span>
                              </div>;
                            })}
                            <p className="market-pulse-footnote">Unavailable or stale provider values remain blank; Qoin does not synthesize prices.</p>
                          </div>
                        </aside>
                      </div> : <div className="empty-state"><strong>No instruments saved yet.</strong><p>Browse the market and save instruments you want to follow.</p><button className="primary-button" onClick={() => setTab("Explore")}>Browse markets</button></div>}
                      <DemoArchiveCollection />
                    </section>
          </section>
          <section className={`home-column explore-column ${tab === "Explore" ? "mobile-tab-active" : "mobile-tab-hidden"}`} aria-label="Explore">
            <section className="content-section">
                      <div className="explore-workspace">
                      <div className="explore-main-column">
                      <section className="exchange-selector" aria-label="Exchange and quote currency filters">
                        <div className="exchange-selector-heading"><div><p className="eyebrow">MARKET DISCOVERY</p><h3>Exchange and quote currency</h3><p>Filter the instrument registry by its published venue and quote currency.</p></div><span className="exchange-selector-count">{availableVenues.length} venues</span></div>
                        <div className="exchange-selector-controls">
                          <label><span>Exchange / venue</span><select value={venueFilter} onChange={(event) => setVenueFilter(event.target.value)}><option>All exchanges</option>{availableVenues.map((venue) => <option key={venue} value={venue}>{venue}</option>)}</select></label>
                          <label><span>Quote currency</span><select value={quoteCurrencyFilter} onChange={(event) => setQuoteCurrencyFilter(event.target.value)}><option>All quote currencies</option>{availableQuoteCurrencies.map((currency) => <option key={currency} value={currency}>{currency}</option>)}</select></label>
                        </div>
                        <div className="exchange-selector-footnote"><span>Execution broker preferences remain separate from market-data venue.</span><button type="button" onClick={() => { setVenueFilter("All exchanges"); setQuoteCurrencyFilter("All quote currencies"); }}>Reset filters</button></div>
                      </section>
                      <label className="search-box"><span>⌕</span><input value={query} onChange={(e) => setQuery(e.target.value)} placeholder="Search instruments, symbols or venues" /></label>
                      <div className="filter-row">{["All", "Crypto", "Equities", "FX", "Indices", "Commodities"].map((name) => <button key={name} className={market === name ? "filter active" : "filter"} onClick={() => setMarket(name)}>{name}</button>)}</div>
                      {registryError ? <p className="disclaimer" role="alert">Instrument registry unavailable: {registryError}. No sample instruments are being substituted.</p> : null}
                       {discovered.length ? <div className="instrument-grid">{discovered.map((item) => <InstrumentCard key={item.symbol} item={item} onOpen={() => openInstrument(item)} mode={cardModeBySymbol[item.symbol] || "live"} onSelectMode={(nextMode) => switchInstrumentMode(item, nextMode)} algorithmId={algorithmBySymbol[item.engineSymbol] || "qoin-vector-baseline"} algorithms={catalogue?.algorithms || []} onSelectAlgorithm={(algorithmId)=>void selectCardAlgorithm(item,algorithmId)} live={{...liveBySymbol[item.engineSymbol.toUpperCase()],decision:algorithmDecisions[item.engineSymbol.toUpperCase()] || liveBySymbol[item.engineSymbol.toUpperCase()]?.decision}} action={{ label: "＋ Add to archive", onClick: () => toggleArchive(item.symbol) }} social={exploreSocial[item.symbol]||{liked:false,comments:[]}} onLike={()=>toggleExploreLike(item.symbol)} onComments={()=>openExploreComments(item.symbol,item.symbol,item.name)} />)}</div> : <div className="empty-state"><strong>No instruments found.</strong><p>Try another name or market.</p></div>}
                      <section className="algorithm-catalogue" aria-label="Research algorithm catalogue">
                        <div className="coverage-heading"><div><p className="eyebrow">STRATEGY LIBRARY</p><h3>Research algorithms</h3><p>Independent models, explicit versions and declared market requirements.</p></div><span className="coverage-status">{catalogue?.selection_enabled ? "SELECTION ENABLED" : "READ-ONLY CATALOGUE"}</span></div>
                        {catalogue?.algorithms?.length ? <div className="algorithm-grid">{catalogue.algorithms.map((algorithm) => <article className="algorithm-card" key={algorithm.algorithm_id}>
                          <div className="algorithm-card-top"><div><strong>{algorithm.display_name}</strong><small>{algorithm.algorithm_id} · {algorithm.version}</small></div><span className={"algorithm-status " + algorithm.status}>{algorithm.status}</span></div>
                          <p>{algorithm.description}</p>
                          <dl><div><dt>Markets</dt><dd>{algorithm.supported_asset_classes.join(" · ") || "Not declared"}</dd></div><div><dt>Venues</dt><dd>{algorithm.supported_venues.join(" · ") || "Not declared"}</dd></div><div><dt>Timeframes</dt><dd>{algorithm.supported_timeframes.join(" · ") || "Not declared"}</dd></div><div><dt>Data providers</dt><dd>{algorithm.supported_market_data_providers.join(" · ") || "Not declared"}</dd></div><div><dt>Required features</dt><dd>{algorithm.required_features.join(" · ") || "None declared"}</dd></div><div><dt>Risk profile</dt><dd>{algorithm.risk_profile}</dd></div></dl>
                          <div className="algorithm-card-footer"><span>Validation: {algorithm.evaluation_status.replaceAll("_", " ")}</span><span>{algorithm.execution_mode.replaceAll("_", " ")}</span></div>
                        </article>)}</div> : <p className="coverage-unavailable">{catalogueStatus === "loading" ? "Loading algorithm manifests…" : "No algorithm manifests are currently published by the engine."}</p>}
                        <p className="coverage-disclaimer">{catalogue?.note || "Algorithm selection and paid entitlements are not assumed. A manifest describes capabilities; it does not prove independent validation, profitable performance or user access."}</p>
                      </section>
                      <details className="advanced-research-tools">
                        <summary><span><strong>Advanced research and operations</strong><small>Market coverage, broker readiness, multi-horizon analysis and paper operations</small></span><b aria-hidden="true">＋</b></summary>
                      <section className="coverage-preview" aria-label="Market access tier preview">
                        <div className="coverage-heading"><div><p className="eyebrow">MARKET ACCESS DESIGN</p><h3>Coverage tiers</h3><p>Market-data breadth is separate from algorithm performance and broker execution.</p></div><span className="coverage-status">{catalogueStatus === "loaded" ? (catalogue?.market_access_tiers_enabled ? "ACCESS ENABLED" : "PREVIEW ONLY") : catalogueStatus === "loading" ? "LOADING CATALOGUE" : "CATALOGUE UNAVAILABLE"}</span></div>
                        {catalogue?.market_access_tiers?.length ? <div className="coverage-grid">{catalogue.market_access_tiers.map((tier) => <article className="coverage-card" key={tier.tier_id}>
                          <div className="coverage-card-top"><strong>{tier.display_name}</strong><span>{tier.status}</span></div>
                          <div className="coverage-primary"><b>{tier.max_active_instruments}</b><span>active instruments</span></div>
                          <dl><div><dt>Markets</dt><dd>{tier.asset_classes.join(" · ")}</dd></div><div><dt>History</dt><dd>{tier.historical_depth_days} days</dd></div><div><dt>Timeframes</dt><dd>{tier.supported_timeframes.join(" · ")}</dd></div><div><dt>Data providers</dt><dd>{tier.market_data_providers.join(" · ") || "None listed"}</dd></div><div><dt>Execution brokers</dt><dd>{tier.execution_brokers.length ? tier.execution_brokers.join(" · ") : "None — research only"}</dd></div></dl>
                          <p>{tier.notes}</p>
                        </article>)}</div> : <p className="coverage-unavailable">{catalogueStatus === "loading" ? "Loading proposed market coverage…" : "Market coverage catalogue could not be loaded. Instrument availability remains provider-dependent."}</p>}
                        <p className="coverage-disclaimer">These are proposed coverage limits, not active subscriptions, prices or enforced permissions. Finnhub coverage requires a configured key and eligible data; no live broker execution is connected.</p>
                      </section>
                      <BrokerCollectionPanel />
                      <MultiHorizonPanel instruments={instruments} />
                      <InvestmentPlanPanel user={firebaseUser} />
                      <OperatingCyclePanel authenticated={Boolean(firebaseUser)} accountKey={firebaseUser?.uid || ""} onRequireAuth={requireAuthentication} />
                      </details>
                      <section className="news-section">
                        <div className="news-heading"><div><p className="eyebrow">GLOBAL FINANCIAL INTELLIGENCE</p><h3>News & macro events</h3><p>Provider-attributed headlines. Publication timestamps and original links are preserved.</p></div><span className="news-status">{newsStatus}</span></div>
                        <div className="filter-row">{["general", "forex", "crypto", "merger"].map((category) => <button key={category} className={newsCategory === category ? "filter active" : "filter"} onClick={() => setNewsCategory(category)}>{category}</button>)}</div>
                        {news.length ? <div className="news-list">{news.map((item) => <article className="news-item" key={String(item.id)}><div className="news-meta"><span>{item.source}</span><span>{item.published_at_ms ? new Date(item.published_at_ms).toLocaleString() : "Timestamp unavailable"}</span></div><a href={item.url} target="_blank" rel="noreferrer">{item.headline}</a><p>{item.summary}</p>{item.related && <small>Related: {item.related}</small>}</article>)}</div> : <p className="provider-empty">{newsStatus === "loading" ? "Loading sourced headlines…" : newsStatus + ". Configure FINNHUB_API_KEY on the backend to load live news. No placeholder headlines are generated."}</p>}
                      </section>
                      <section className="macro-section">
                        <div className="news-heading"><div><p className="eyebrow">UPCOMING CATALYSTS</p><h3>Economic calendar</h3><p>Scheduled releases from the configured provider, with actual, estimate and previous values where published.</p></div><span className="news-status">{calendarStatus}</span></div>
                        {macroEvents.length ? <div className="macro-list">{macroEvents.map((item,index) => <article className="macro-item" key={item.time + item.country + item.event + index}>
                          <div><strong>{item.event}</strong><small>{item.country} · {item.time} · {item.impact || "Impact not supplied"}</small></div>
                          <div className="macro-values"><span>Actual <b>{item.actual ?? "—"}</b></span><span>Estimate <b>{item.estimate ?? "—"}</b></span><span>Previous <b>{item.previous ?? "—"}</b></span></div>
                        </article>)}</div> : <p className="provider-empty">{calendarStatus === "loading" ? "Loading economic calendar…" : calendarStatus + ". Configure FINNHUB_API_KEY to load macro events. No event dates are fabricated."}</p>}
                      </section>
                      </div>
                      <aside className="explore-market-sidebar" aria-label="Your market watchlist">
                        <div className="market-pulse-panel">
                          <div className="market-pulse-heading"><strong>Your watchlist</strong><span>{archived.length} SAVED</span></div>
                          <p className="market-pulse-copy">Live provider snapshots for instruments already in your Archive.</p>
                          {archived.length ? archived.slice(0, 8).map((item) => {
                            const snapshot = liveBySymbol[item.engineSymbol.toUpperCase()];
                            return <button className="market-pulse-row explore-watch-row" key={item.symbol} onClick={() => openInstrument(item)}>
                              <span><strong>{item.symbol}</strong><small>{item.name}</small></span>
                              <span><strong>{snapshot?.state?.last_price != null ? snapshot.state.last_price.toLocaleString(undefined,{maximumFractionDigits:8}) : "—"}</strong><small>{snapshot?.decision?.action?.toUpperCase() || "NO LIVE DATA"}</small></span>
                            </button>;
                          }) : <p className="market-pulse-footnote">Add an instrument to your Archive to build a watchlist.</p>}
                          <p className="market-pulse-footnote">Unavailable or stale provider values remain blank. Qoin never fabricates a quote.</p>
                        </div>
                        <div className="market-pulse-panel explore-engine-panel">
                          <div className="market-pulse-heading"><strong>Research engine</strong><span>{health ? "CONNECTED" : "CHECKING"}</span></div>
                          <p className="market-pulse-copy">Research and historical replay only. No live order execution is available.</p>
                        </div>
                      </aside>
                      </div>
                      <DemoExploreCollection
                        social={exploreSocial}
                        algorithms={catalogue?.algorithms || []}
                        onLike={toggleExploreLike}
                        onComments={(id,symbol,name)=>openExploreComments(id,symbol,name)}
                        onOpenInstrument={(symbol)=>{const match=instruments.find((item)=>item.symbol.toUpperCase()===symbol.toUpperCase());if(match)openInstrument(match);}}
                        onSelectMode={(symbol,mode)=>{const match=instruments.find((item)=>item.symbol.toUpperCase()===symbol.toUpperCase());if(match)switchInstrumentMode(match,mode);}}
                        onSelectAlgorithm={(symbol,algorithmId)=>{const match=instruments.find((item)=>item.symbol.toUpperCase()===symbol.toUpperCase());if(match)void selectCardAlgorithm(match,algorithmId);}}
                      />
                    </section>
          </section>
          <section className="home-column mechanics-column desktop-mechanics-column" aria-label="Mechanics">
            <section className="content-section mechanics-workspace-section">
              <div className="section-heading"><div><p className="eyebrow">RESEARCH WORKSPACE</p><h2>Mechanics</h2><p>Understand how Qoin evaluates market structure, data quality, vector movement and risk.</p></div></div>
              <DemoMechanicsChats />
            </section>
          </section>
        </main>}
      </div>

      <footer className="footer"><span>QOIN · MARKET INTELLIGENCE</span><span>RESEARCH MODE · NO LIVE EXECUTION</span></footer>

      <nav className="floating-navigation" aria-label="Primary navigation">
        <button type="button" className={tab === "Archive" ? "floating-nav-item active" : "floating-nav-item"} aria-label="Archive" title="Archive" aria-current={tab === "Archive" ? "page" : undefined} onClick={() => { setAccountPage(null); setTab("Archive"); closeInstrument(); }}><span className="floating-nav-icon" aria-hidden="true">◈</span><span className="floating-nav-label">Archive</span></button>
        <button type="button" className={tab === "Explore" ? "floating-nav-item active" : "floating-nav-item"} aria-label="Explore" title="Explore" aria-current={tab === "Explore" ? "page" : undefined} onClick={() => { setAccountPage(null); setTab("Explore"); closeInstrument(); }}><span className="floating-nav-icon" aria-hidden="true">⌕</span><span className="floating-nav-label">Explore</span></button>
      </nav>



      {selected && <main className="instrument-page-shell"><section className="vector-modal mechanics-modal instrument-page" aria-labelledby="vector-title">
        <header className="instrument-page-header"><div><button className="instrument-back-link" onClick={closeInstrument}>← Back to {tab === "Archive" ? "Archive" : "Explore"}</button><p className="eyebrow">{selectedMode === "backtest" ? "HISTORICAL RESEARCH" : "LIVE MARKET RESEARCH"}</p><h1 id="vector-title">{selected.name}</h1><p>{selected.symbol} <i>·</i> {selected.market} <i>·</i> {selected.venue}</p></div><div className="instrument-page-header-actions"><div className="instrument-mode-switch" role="group" aria-label="Research mode"><button type="button" aria-pressed={selectedMode==="live"} className={selectedMode==="live"?"active":""} onClick={()=>switchInstrumentMode(selected,"live")}>Live research</button><button type="button" aria-pressed={selectedMode==="backtest"} className={selectedMode==="backtest"?"active":""} onClick={()=>switchInstrumentMode(selected,"backtest")}>Backtest</button></div><button className="instrument-save-button" onClick={() => toggleArchive(selected.symbol)}>{selected.archived ? "In your Archive ✓" : "＋ Save to Archive"}</button></div></header>
        <div className="instrument-page-body">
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
          {selectedMode === "live" && <div className="mechanics-tabs" role="tablist" aria-label="Instrument research views">{selectedAlgorithmId==="qoin-measure-ledger-v2" ? <><button type="button" role="tab" aria-selected={mechanicsTab === "sets"} className={mechanicsTab === "sets" ? "active" : ""} onClick={() => setMechanicsTab("sets")}>Measure &amp; Ledger</button><button type="button" role="tab" aria-selected={mechanicsTab === "insight"} className={mechanicsTab === "insight" ? "active" : ""} onClick={() => setMechanicsTab("insight")}>Decision insight</button></> : <><button type="button" role="tab" aria-selected={mechanicsTab === "vector"} className={mechanicsTab === "vector" ? "active" : ""} onClick={() => setMechanicsTab("vector")}>Vector mechanics</button><button type="button" role="tab" aria-selected={mechanicsTab === "sets"} className={mechanicsTab === "sets" ? "active" : ""} onClick={() => setMechanicsTab("sets")}>Measure Ledger</button><button type="button" role="tab" aria-selected={mechanicsTab === "insight"} className={mechanicsTab === "insight" ? "active" : ""} onClick={() => setMechanicsTab("insight")}>Decision insight</button></>}</div>}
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
            <BacktestPanel symbol={selected.engineSymbol} venue={selected.engineVenue} algorithmId={selectedAlgorithmId} algorithmVersion={selectedAlgorithm?.version||(selectedAlgorithmId==="qoin-measure-ledger-v2"?"measure-ledger-v2":"edge-map-v1")} algorithmName={selectedAlgorithm?.display_name||selectedAlgorithmId} />
          </section> : mechanicsTab === "insight" ? <DecisionInsightPanel decision={vector} /> : selectedAlgorithmId==="qoin-measure-ledger-v2" ? <><MeasureLedgerDecisionPanel decision={vector} /><SetLedgerPanel ledger={setLedger} status={setLedgerStatus} /></> : mechanicsTab === "vector" ? <>
          <div className="vector-intro"><div><strong>Vector space</strong><p>Actual seven-force engine features, attention interactions and connected decision output.</p></div><span className="preview-tag">{streamStatus.toUpperCase()}</span></div>
          <VectorSpaceMechanics decision={vector} marketState={marketState} lastEvent={lastEvent} marketVector={marketVector} history={vectorHistory} />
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
                          style={weight == null ? undefined : { background: `rgba(157, 228, 176, ${0.08 + weight * 0.82})`, color: "#EDF5EF" }}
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
      </section></main>}

      {commentsTarget?<div className="qoin-comments-backdrop" role="presentation" onMouseDown={e=>{if(e.target===e.currentTarget)setCommentsTarget(null)}}>
       <section className="qoin-comments-surface" role="dialog" aria-modal="true" aria-labelledby="qoin-comments-title">
        <header className="qoin-comments-header"><div><p className="eyebrow">{commentsTarget.symbol}</p><h2 id="qoin-comments-title">Comments · {commentsTarget.name}</h2></div><button type="button" className="qoin-comments-close" aria-label="Close comments" onClick={()=>setCommentsTarget(null)}>×</button></header>
        <div className="qoin-comments-list">{(exploreSocial[commentsTarget.id]?.comments||[]).length?(exploreSocial[commentsTarget.id]?.comments||[]).map(c=><article className="qoin-comment" key={c.id}><div><strong>{c.author}</strong><time>{new Date(c.createdAt).toLocaleString()}</time></div><p>{c.body}</p></article>):<div className="qoin-comments-empty"><strong>No comments yet</strong><p>Start the discussion about this instrument.</p></div>}</div>
        <form className="qoin-comment-composer" onSubmit={e=>{e.preventDefault();submitExploreComment()}}><textarea value={commentDraft} onChange={e=>setCommentDraft(e.target.value)} placeholder="Share a research observation…" rows={3} maxLength={1200}/><button type="submit" className="primary-button" disabled={!commentDraft.trim()}>Post comment</button></form>
       </section></div>:null}
    </div>
  );
}
