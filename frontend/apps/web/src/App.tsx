import "./firebase";

const QOIN_DEFAULT_AVATAR_URL = "https://images.unsplash.com/photo-1500648767791-00dcc994a43e?w=160&h=160&fit=crop&crop=faces&auto=format";
import { signInWithGoogle } from "./firebase";
import MechanicsScreen from "./components/MechanicsScreen";
import MarketCoveragePanel from "./components/MarketCoveragePanel";
import PaymentsPage from "./components/PaymentsPage";
import TradingChart from "./components/TradingChart";
import BinanceSpotCredentialConnect from "./components/BinanceSpotCredentialConnect";
import BrokerCredentialConnect from "./components/BrokerCredentialConnect";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { CSSProperties } from "react";
import { createPortal } from "react-dom";
import { clearQoinPrivateCache } from "@qoin/cache";
import { DEMO_ARCHIVE } from "@qoin/core";

import { type QoinUser, requestQoinEmailCode, verifyQoinEmailCode, signOutQoinUser, subscribeQoinAuth, getQoinBrokerSelections, saveQoinBrokerSelections } from "@qoin/core";
import { getQoinCostScheduleRows, getQoinAlgorithmDecision, getQoinAlgorithmSelections, getQoinMarketState, getInstrumentVector, getInstrumentVectorHistory, getQoinInstruments, getQoinStocksInstruments, getQoinAlgorithmCatalogue, getQoinBrokerCatalogue, getQoinBrokerReadiness, getQoinBrokerAccounts, getQoinBrokerAccountInstruments, getQoinBrokerAccountPurposeSelections, putQoinBrokerAccountPurposeSelection, getQoinTradingPreferences, saveQoinTradingPreferences, getQoinNotifications, getQoinNotificationPreferences, updateQoinNotificationPreferences, recordQoinNotification, markQoinNotificationsRead, getQoinPokeConfig, saveQoinPokeConfig, startQoinPoke, pauseQoinPoke, resumeQoinPoke, stopQoinPoke, getQoinPokeSession, getQoinPokeSessionHistory, getQoinInstrumentPoke, startQoinInstrumentPoke, pauseQoinInstrumentPoke, resumeQoinInstrumentPoke, stopQoinInstrumentPoke, type QoinInstrumentPokeSnapshot, type QoinPokeSessionSnapshot, getQoinScannerState, getQoinValidatedOpportunities, startQoinScanner, stopQoinScanner, type QoinScannerSnapshot, type QoinValidatedOpportunity, type QoinOperatingCycleConfig, type QoinOperatingCycleSnapshot, type QoinPaperSessionSnapshot, type QoinPaperAccountConfig, type QoinCostField, subscribeQoinStream, QOIN_FEATURE_NAMES, type QoinAlgorithmCatalogue, type QoinVectorDecision, type QoinVectorHistory, type QoinMarketState, type QoinInstrument, type QoinStreamUpdate, type QoinMarketEvent, type QoinNotificationPreferences, type QoinBrokerAccount, type QoinTradingPreferences, type QoinBrokerAccountPurpose } from "@qoin/core";

function getModalOwnerStyle(zone: "archive" | "mechanics"): Record<string, string> {
  if (typeof window === "undefined" || window.innerWidth < 1000) return {};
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
  liveTimingEligible?: boolean;
  entryTimingState?: string;
  exitTimingState?: string;
};



const DEMO_ARCHIVE_INSTRUMENTS: Instrument[] = DEMO_ARCHIVE.map((item) => ({
  symbol: item.symbol.replaceAll("/", ""),
  name: item.name,
  market: ({ crypto: "Crypto", equity: "Equities", commodity: "Commodities", fx: "FX", index: "Indices" } as const)[item.assetClass],
  engineSymbol: item.symbol.replaceAll("/", ""),
  description: item.thesis,
  venue: item.venue,
  engineVenue: "demo",
  provider: "Qoin demo archive",
  providerStatus: "Sample data · not a live quote",
  quoteCurrency: item.quote,
  archived: true,
  color: "#F0B90B",
  demo: true,
}));

type Tab = "Archive" | "Explore";
type ExploreComment = { id:string; author:string; body:string; createdAt:number };
type ExploreSocialState = { liked:boolean; likes:number; comments:ExploreComment[] };

function loadExploreSocialState():Record<string,ExploreSocialState>{try{const raw=window.localStorage.getItem("qoin:explore-social:v1");if(!raw)return {};const parsed:unknown=JSON.parse(raw);if(!parsed||typeof parsed!=="object"||Array.isArray(parsed))return {};return Object.fromEntries(Object.entries(parsed).map(([key,value])=>{const item=value as Partial<ExploreSocialState>;return [key,{liked:Boolean(item?.liked),likes:Math.max(0,Number(item?.likes)|| (item?.liked?1:0)),comments:Array.isArray(item?.comments)?item.comments.filter((c):c is ExploreComment=>Boolean(c&&typeof c.id==="string"&&typeof c.author==="string"&&typeof c.body==="string"&&typeof c.createdAt==="number")):[]}]}))}catch{return {}}}

function buildExploreStockItems(registry: Instrument[]): Instrument[] {
  // The caller has already intersected the public stock registry and asset-class catalogue.
  return registry;
}

function instrumentSlug(symbol: string): string { return symbol.replace(/[^a-zA-Z0-9]+/g, "-").replace(/^-|-$/g, "").toUpperCase(); }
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
  return QOIN_FEATURE_SHORT_NAMES[name] || name.replace(/_/g, " ").slice(0, 8).toUpperCase();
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
  return QOIN_FEATURE_EXPLANATIONS[name] || name.replace(/_/g, " ");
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
        <td>{item.name.replace(/_/g, " ")}</td><td>{item.raw_value.toPrecision(5)}</td><td>{item.transform}</td><td>{item.scale}</td>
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
  const missing = Object.entries(decision?.data_coverage || {}).filter(([, available]) => available === false).map(([name]) => name.replace(/_/g, " "));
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
  const renderFeature = (item: NonNullable<QoinVectorDecision["feature_trace"]>[number]) => <div className="decision-insight-feature" key={item.name}><span>{explainQoinFeature(item.name)}</span><strong>{item.directional_contribution?.toFixed(4) ?? "Not reported"}</strong><small>{item.name.replace(/_/g, " ")} · observed {item.raw_value.toFixed(4)} · normalized {item.normalized_value.toFixed(4)}</small></div>;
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
      title: event.event_type.replace(/_/g, " "),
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
function providerLogoUrl(provider?: string, venue?: string): string | undefined {
  const identity = [provider, venue].filter(Boolean).join(" ").toLowerCase();
  const domains: Array<[RegExp, string]> = [
    [/binance/, "binance.com"], [/exness/, "exness.com"], [/alpaca/, "alpaca.markets"],
    [/oanda/, "oanda.com"], [/ctrader|spotware/, "ctrader.com"], [/\big\b|ig markets/, "ig.com"],
    [/kraken/, "kraken.com"], [/coinbase/, "coinbase.com"], [/bybit/, "bybit.com"],
    [/okx/, "okx.com"], [/bitget/, "bitget.com"], [/interactive brokers|\bibkr\b/, "interactivebrokers.com"],
    [/tradier/, "tradier.com"], [/capital\.com|capitalcom/, "capital.com"], [/pepperstone/, "pepperstone.com"],
    [/\bxm\b/, "xm.com"], [/forex\.com/, "forex.com"], [/\bderiv\b/, "deriv.com"],
    [/tastytrade/, "tastytrade.com"],
  ];
  const match = domains.find(([pattern]) => pattern.test(identity));
  return match ? "https://www.google.com/s2/favicons?domain=" + match[1] + "&sz=128" : undefined;
}

function InstrumentCard({ item, onOpen, live, onDiscuss, social, onLike, sector, archiveFeatures = false, showValidatedOpportunity = false }: {
  item: Instrument; onOpen: () => void;
  live?: { state?: QoinMarketState; decision?: QoinVectorDecision; event?: QoinStreamUpdate["event"] };
  onDiscuss?: () => void; social?: ExploreSocialState; onLike?: () => void; sector?: string;
  archiveFeatures?: boolean; showValidatedOpportunity?: boolean;
}) {
  const price = live?.state?.last_price ?? live?.state?.mark_price ?? (item.demo ? item.demoPrice : undefined);
  const priceMetricLabel = live?.state?.last_price != null ? "Last price" : live?.state?.mark_price != null ? "Mark price" : "Last price";
  const action = live?.decision?.action;
  const spread = live?.state?.spread_bps;
  const bid = live?.state?.best_bid;
  const ask = live?.state?.best_ask;
  const comments = social?.comments || [];
  const latestComment = comments[comments.length - 1];
  const [chartOpen, setChartOpen] = useState(false);
  const [instrumentPoke, setInstrumentPoke] = useState<QoinInstrumentPokeSnapshot | null>(null);
  const [instrumentPokeBusy, setInstrumentPokeBusy] = useState(false);
  const [instrumentPokeLoaded, setInstrumentPokeLoaded] = useState(false);
  const [instrumentPokeError, setInstrumentPokeError] = useState("");
  const pokeSymbol = item.engineSymbol || item.symbol;
  const pokeVenue = item.engineVenue || item.venue || "";
  useEffect(() => {
    if (item.demo || !pokeSymbol || !pokeVenue) { setInstrumentPokeLoaded(true); return; }
    let active = true;
    setInstrumentPokeLoaded(false);
    void getQoinInstrumentPoke(pokeSymbol, pokeVenue).then((snapshot) => { if (active) setInstrumentPoke(snapshot); }).catch(() => undefined).finally(() => { if (active) setInstrumentPokeLoaded(true); });
    return () => { active = false; };
  }, [item.demo, pokeSymbol, pokeVenue]);
  useEffect(() => {
    if (!instrumentPoke?.active || !pokeSymbol || !pokeVenue) return;
    let active = true;
    const refresh = () => { void getQoinInstrumentPoke(pokeSymbol, pokeVenue).then((snapshot) => { if (active) setInstrumentPoke(snapshot); }).catch(() => undefined); };
    const interval = window.setInterval(refresh, 5000);
    return () => { active = false; window.clearInterval(interval); };
  }, [instrumentPoke?.active, pokeSymbol, pokeVenue]);

  const runInstrumentPoke = async (action: "start" | "pause" | "resume" | "stop") => {
    if (instrumentPokeBusy || !pokeSymbol || !pokeVenue || item.demo) return;
    setInstrumentPokeBusy(true); setInstrumentPokeError("");
    try {
      const snapshot = action === "start" ? await startQoinInstrumentPoke(pokeSymbol, pokeVenue)
        : action === "pause" ? await pauseQoinInstrumentPoke(pokeSymbol, pokeVenue)
        : action === "resume" ? await resumeQoinInstrumentPoke(pokeSymbol, pokeVenue)
        : await stopQoinInstrumentPoke(pokeSymbol, pokeVenue);
      // Confirm the lifecycle from a fresh owner-scoped GET after the action
      // endpoint returns; an accepted POST is not itself a running-state proof.
      const confirmed = await getQoinInstrumentPoke(pokeSymbol, pokeVenue);
      const lifecycleConfirmed = action === "start" || action === "resume"
        ? confirmed.active && !confirmed.paused
        : action === "pause" ? confirmed.paused
        : !confirmed.active && !confirmed.paused;
      if (!lifecycleConfirmed) {
        throw new Error("Instrument Poke request was accepted, but the authoritative backend snapshot does not confirm the requested state.");
      }
      setInstrumentPoke(confirmed ?? snapshot);
      setInstrumentPokeError("");
    } catch (error) {
      setInstrumentPokeError(error instanceof Error ? error.message : "Instrument Poke action failed.");
      void getQoinInstrumentPoke(pokeSymbol, pokeVenue).then(setInstrumentPoke).catch(() => undefined);
    }
    finally { setInstrumentPokeBusy(false); }
  };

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
            <span className="market-card-avatar" aria-hidden="true">{item.symbol.slice(0, 1)}{providerLogoUrl(item.provider, item.venue) ? <img src={providerLogoUrl(item.provider, item.venue)} alt="" loading="lazy" onError={event => { event.currentTarget.style.display = "none"; }} /> : null}</span>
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
            {showValidatedOpportunity && item.validatedDecision ? <small className="market-card-data-label" style={{display:"block",marginTop:5,color:item.liveTimingEligible ? "#0ECB81" : item.exitTimingState === "exit_required" ? "#F6465D" : "#F0B90B"}}>{item.liveTimingEligible ? "LIVE TIMING ELIGIBLE" : item.exitTimingState === "exit_required" ? "EDGE VALIDATED · EXIT REQUIRED" : item.entryTimingState === "not_eligible" ? "EDGE VALIDATED · ENTRY NOT ELIGIBLE" : "EDGE VALIDATED · TIMING PENDING"}</small> : null}
            {showValidatedOpportunity && item.validatedDecision && !item.liveTimingEligible ? <small className="market-card-data-label" style={{display:"block",marginTop:3}}>Entry: {item.entryTimingState || "pending"} · Exit: {item.exitTimingState || "pending"}</small> : null}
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
          <button type="button" className="market-card-action" onClick={(event) => { event.stopPropagation(); onOpen(); }}>
            <span aria-hidden="true">↗</span><small>Open Mechanics</small>
          </button>
          <button type="button" className="market-card-action" aria-label={(instrumentPoke?.active ? (instrumentPoke.paused ? "Resume" : "Pause") : "Start") + " independent Poke for " + item.name} disabled={item.demo || instrumentPokeBusy || !instrumentPokeLoaded || !pokeVenue} onClick={(event) => { event.stopPropagation(); void runInstrumentPoke(!instrumentPoke?.active ? "start" : instrumentPoke.paused ? "resume" : "pause"); }}>
            <span aria-hidden="true">◉</span><small>{item.demo ? "Unavailable" : instrumentPokeBusy ? "Poke…" : !instrumentPokeLoaded ? "Loading…" : instrumentPoke?.active ? (instrumentPoke.paused ? "Resume Poke" : "Pause Poke") : "Start Poke"}</small>
          </button>
          {instrumentPoke?.active ? <button type="button" className="market-card-action" disabled={instrumentPokeBusy} onClick={(event) => { event.stopPropagation(); void runInstrumentPoke("stop"); }}><span aria-hidden="true">■</span><small>Stop Poke</small></button> : null}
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
      {instrumentPokeError ? <p className="market-card-poke-error" role="alert">{instrumentPokeError}</p> : null}
      {instrumentPoke?.cycle_id ? <p className="market-card-poke-status" aria-live="polite">Independent simulated Poke · {instrumentPoke.active ? (instrumentPoke.paused ? "Paused" : "Running") : "Stopped"} · {instrumentPoke.account?.events ?? 0} events · Equity {instrumentPoke.account?.equity?.toLocaleString(undefined,{maximumFractionDigits:2}) ?? "—"}{instrumentPoke.account?.pending_exit_reason ? ` · Exit ${instrumentPoke.account.pending_exit_reason.replaceAll("_"," ")}` : ""}</p> : null}
    </article>
    {chartOpen ? createPortal(<div className="qoin-chart-sheet-backdrop" data-modal-zone={archiveFeatures ? "archive" : "market"} style={archiveFeatures ? getModalOwnerStyle("archive") as CSSProperties : undefined} role="presentation" onMouseDown={(event) => { if (event.target === event.currentTarget) setChartOpen(false); }}>
      <section className="qoin-chart-sheet" role="dialog" aria-modal="true" aria-label={item.name + " price chart"}>
        <header className="qoin-chart-sheet-header"><div><span>MARKET CHART</span><strong>{item.name}</strong></div><button type="button" onClick={() => setChartOpen(false)} aria-label="Close chart">×</button></header>
        <div className="qoin-chart-sheet-content"><TradingChart symbol={item.engineSymbol} market={item.market} name={item.name} venue={item.engineVenue} mode="live" /></div>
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

function createDefaultPokeAccount(): QoinPaperAccountConfig {
  return {
    symbol: "", venue: "", quote_currency: "",
    // Owner capital, notional, fees and slippage must be entered explicitly.
    // Contract increments and activity configuration are resolved server-side.
    initial_cash: 0, notional_per_trade: 0, contract_multiplier: 0,
    quantity_step: 0, reinvest_profits: true, fee_bps: -1, slippage_bps: -1,
    stop_loss_bps: null, take_profit_bps: null, trailing_stop_bps: null, max_drawdown_pct_limit: null,
    activity_unit: "ticks", activity_threshold: null,
    cost_overrides: {},
  };
}

function normalizePokeAccount(account: QoinPaperAccountConfig): QoinPaperAccountConfig {
  return {
    ...account,
    symbol: account.symbol.trim().toUpperCase(),
    venue: account.venue.trim().toLowerCase(),
    quote_currency: account.quote_currency.trim().toUpperCase(),
    initial_cash: Number(account.initial_cash),
    notional_per_trade: Number(account.notional_per_trade),
    contract_multiplier: Number(account.contract_multiplier),
    quantity_step: Number(account.quantity_step),
    fee_bps: Number(account.fee_bps),
    slippage_bps: Number(account.slippage_bps),
    stop_loss_bps: account.stop_loss_bps == null ? null : Number(account.stop_loss_bps),
    take_profit_bps: account.take_profit_bps == null ? null : Number(account.take_profit_bps),
    trailing_stop_bps: account.trailing_stop_bps == null ? null : Number(account.trailing_stop_bps),
    max_drawdown_pct_limit: account.max_drawdown_pct_limit == null ? null : Number(account.max_drawdown_pct_limit),
    execution_latency_ms: account.execution_latency_ms == null ? undefined : Number(account.execution_latency_ms),
    max_order_age_ms: account.max_order_age_ms == null ? undefined : Number(account.max_order_age_ms),
    activity_threshold: account.activity_threshold == null ? null : Number(account.activity_threshold),
    cost_overrides: {
      ...account.cost_overrides,
      funding_bps_per_interval: account.cost_overrides?.funding_bps_per_interval == null
        ? undefined : Number(account.cost_overrides.funding_bps_per_interval),
    },
  };
}

function validPokeAccount(account: QoinPaperAccountConfig): boolean {
  const stops = [account.stop_loss_bps, account.take_profit_bps, account.trailing_stop_bps];
  return account.symbol.length > 0 && account.venue.length > 0
    && [account.initial_cash, account.notional_per_trade, account.fee_bps, account.slippage_bps].every(Number.isFinite)
    && account.initial_cash > 0 && account.notional_per_trade > 0 && account.notional_per_trade <= account.initial_cash
    && account.fee_bps >= 0 && account.fee_bps <= 100
    && account.slippage_bps >= 0 && account.slippage_bps <= 100
    && (account.cost_overrides?.funding_bps_per_interval == null
      || (Number.isFinite(account.cost_overrides.funding_bps_per_interval)
        && Math.abs(account.cost_overrides.funding_bps_per_interval) < 10_000))
    && stops.every(value => value == null || (Number.isFinite(value) && value > 0 && value <= 10_000))
    && (account.max_drawdown_pct_limit == null || (Number.isFinite(account.max_drawdown_pct_limit) && account.max_drawdown_pct_limit > 0 && account.max_drawdown_pct_limit <= 100))
    && (account.execution_latency_ms == null || (Number.isInteger(account.execution_latency_ms) && account.execution_latency_ms >= 0 && account.execution_latency_ms <= 60_000))
    && (account.max_order_age_ms == null || (Number.isInteger(account.max_order_age_ms) && account.max_order_age_ms >= 1_000 && account.max_order_age_ms <= 86_400_000))
    ;
}

export function OperatingCyclePanel({ authenticated, accountKey, onRequireAuth }: { authenticated: boolean; accountKey: string; onRequireAuth: () => void }) {
  const [minimumObservations, setMinimumObservations] = useState("30");
  const [minimumSignalEvaluations, setMinimumSignalEvaluations] = useState("8");
  const [session, setSession] = useState("0");
  const [accounts, setAccounts] = useState<QoinPaperAccountConfig[]>([createDefaultPokeAccount()]);
  const [selectedAccountIndex, setSelectedAccountIndex] = useState(0);
  const [cycle, setCycle] = useState<QoinOperatingCycleSnapshot | null>(null);
  const [paper, setPaper] = useState<QoinPaperSessionSnapshot | null>(null);
  const [pokeHistory, setPokeHistory] = useState<{ decisions: Record<string, unknown>[]; trades: Record<string, unknown>[] } | null>(null);
  const [status, setStatus] = useState("");
  const [busy, setBusy] = useState(false);
  const loadedForUser = useRef<string | null>(null);
  // Polls and lifecycle-triggered refreshes can overlap. Only the newest
  // request may publish state, otherwise a slow old response can roll the UI
  // back after a newer pause/resume/start operation has completed.
  const refreshSequence = useRef(0);
  const locked = Boolean(cycle?.active || cycle?.paused);
  const form = accounts[selectedAccountIndex] ?? accounts[0] ?? createDefaultPokeAccount();
  const normalizedAccounts = useMemo(() => accounts.map(normalizePokeAccount), [accounts]);
  const durations = [Number(minimumObservations), Number(minimumSignalEvaluations), Number(session)];
  const valid = durations.every(Number.isInteger) && durations[0] >= 1 && durations[0] <= 1_000_000
    && durations[1] >= 1 && durations[1] <= 1_000_000 && durations[2] >= 0 && durations[2] <= 1440
    && normalizedAccounts.length > 0
    && new Set(normalizedAccounts.map(item => `${item.venue}:${item.symbol}`)).size === normalizedAccounts.length
    && normalizedAccounts.every(validPokeAccount);

  const hydrate = useCallback((snapshot: QoinOperatingCycleSnapshot) => {
    setMinimumObservations(String(snapshot.config.minimum_observations));
    setMinimumSignalEvaluations(String(snapshot.config.minimum_signal_evaluations));
    setSession(String(snapshot.config.session_minutes));
    const saved = snapshot.config.paper_accounts;
    setAccounts(saved.length ? saved.map(item => ({ ...createDefaultPokeAccount(), ...item })) : [createDefaultPokeAccount()]);
    setSelectedAccountIndex(0);
  }, []);

  const refresh = useCallback(async () => {
    const sequence = ++refreshSequence.current;
    let result: [QoinOperatingCycleSnapshot, QoinPaperSessionSnapshot, { decisions: Record<string, unknown>[]; trades: Record<string, unknown>[] }];
    try {
      result = await Promise.all([
        getQoinPokeConfig(), getQoinPokeSession(), getQoinPokeSessionHistory({ limit: 10 }),
      ]);
    } catch (error) {
      if (sequence !== refreshSequence.current) return false;
      throw error;
    }
    if (sequence !== refreshSequence.current) return false;
    const [nextCycle, nextPaper, nextHistory] = result;
    setCycle(nextCycle); setPaper(nextPaper); setPokeHistory(nextHistory);
    hydrate(nextCycle);
    loadedForUser.current = accountKey;
    return true;
  }, [accountKey, hydrate]);

  useEffect(() => {
    if (!authenticated) return;
    let active = true;
    const load = async () => {
      const sequence = ++refreshSequence.current;
      try {
        const result = await Promise.all([
          getQoinPokeConfig(), getQoinPokeSession(), getQoinPokeSessionHistory({ limit: 10 }),
        ]);
        if (!active || sequence !== refreshSequence.current) return;
        const [nextCycle, nextPaper, nextHistory] = result;
        setCycle(nextCycle); setPaper(nextPaper); setPokeHistory(nextHistory);
        if (loadedForUser.current !== accountKey) {
          hydrate(nextCycle);
          loadedForUser.current = accountKey;
        }
        setStatus("");
      } catch (error) {
        if (active && sequence === refreshSequence.current) {
          setStatus(error instanceof Error ? error.message : "Poke status unavailable.");
        }
      }
    };
    void load();
    const timer = window.setInterval(() => { void load(); }, 5000);
    return () => {
      active = false;
      refreshSequence.current += 1;
      window.clearInterval(timer);
    };
  }, [authenticated, accountKey, hydrate]);

  const updateAccount = <K extends keyof QoinPaperAccountConfig,>(key: K, value: QoinPaperAccountConfig[K]) => {
    setAccounts(current => current.map((item, index) => index === selectedAccountIndex ? { ...item, [key]: value } : item));
  };
  const addAccount = () => {
    const next = {
      ...createDefaultPokeAccount(),
      venue: form.venue,
      quote_currency: form.quote_currency,
      initial_cash: form.initial_cash,
      notional_per_trade: form.notional_per_trade,
      contract_multiplier: form.contract_multiplier,
      quantity_step: form.quantity_step,
      fee_bps: form.fee_bps,
      slippage_bps: form.slippage_bps,
      cost_overrides: { ...form.cost_overrides },
    };
    setAccounts(current => [...current, next]);
    setSelectedAccountIndex(accounts.length);
  };
  const removeAccount = () => {
    if (locked || accounts.length <= 1) return;
    const next = accounts.filter((_, index) => index !== selectedAccountIndex);
    setAccounts(next);
    setSelectedAccountIndex(Math.min(selectedAccountIndex, next.length - 1));
  };

  const act = async (action: "configure" | "start" | "pause" | "resume" | "stop") => {
    if (!authenticated) { onRequireAuth(); return; }
    if ((action === "configure" || action === "start") && !valid) {
      setStatus("Complete every instrument's symbol, provider, currency, capital, quantity and cost assumptions before saving.");
      return;
    }
    setBusy(true); setStatus("");
    try {
      const config: QoinOperatingCycleConfig = {
        minimum_observations: Number(minimumObservations),
        minimum_signal_evaluations: Number(minimumSignalEvaluations),
        session_minutes: Number(session),
        mode: "paper",
        paper_accounts: normalizedAccounts,
      };
      if (action === "configure") await saveQoinPokeConfig(config);
      else if (action === "start") {
        await saveQoinPokeConfig(config);
        await startQoinPoke();
      } else if (action === "pause") await pauseQoinPoke();
      else if (action === "resume") await resumeQoinPoke();
      else await stopQoinPoke();
      await refresh();
      // Verify the durable backend state; a successful POST/PUT response alone
      // must never be presented as proof that Poke started or stopped.
      const [confirmedCycle, confirmedPaper] = await Promise.all([
        getQoinPokeConfig(), getQoinPokeSession(),
      ]);
      const lifecycleConfirmed =
        action === "start" || action === "resume"
          ? confirmedPaper.active && !confirmedPaper.paused
          : action === "pause"
            ? confirmedPaper.paused
            : action === "stop"
              ? !confirmedPaper.active && !confirmedPaper.paused
              : true;
      if (!lifecycleConfirmed) {
        throw new Error("Poke request was accepted, but the authoritative backend snapshot does not confirm the requested state.");
      }
      if (action === "configure" && JSON.stringify(confirmedCycle.config.paper_accounts) !== JSON.stringify(config.paper_accounts)) {
        throw new Error("Poke configuration was accepted, but the saved owner configuration could not be confirmed.");
      }
      setCycle(confirmedCycle);
      setPaper(confirmedPaper);
      setStatus(action === "stop" ? "Poke stopped and confirmed by the backend." : action === "start" ? "Poke started and confirmed by the backend." : action === "pause" ? "Poke paused and confirmed by the backend." : action === "resume" ? "Poke resumed and confirmed by the backend." : "Configuration saved and confirmed by the backend.");
    } catch (error) {
      setStatus(error instanceof Error ? error.message : "Poke action failed.");
    } finally {
      setBusy(false);
    }
  };

  const money = (value: number, code: string) => code + " " + value.toFixed(2);
  const costFieldSummary = (field?: QoinCostField | null) => {
    if (!field) return "UNAVAILABLE · no resolved provider schedule";
    const availability = field.availability.replaceAll("_", " ").toUpperCase();
    const value = field.value == null ? "—" : `${field.value} ${field.unit}`;
    const source = field.source?.toUpperCase() ?? "—";
    const override = field.override_level?.replaceAll("_", " ").toUpperCase() ?? "—";
    return `${availability} · ${value} · ${source} · ${override}`;
  };
  return <section id="qoin-poke-control-center" className="algorithm-catalogue operating-cycle-panel" aria-label="Poke simulated trading session">
    <div className="coverage-heading"><div><p className="eyebrow">RESEARCH OPERATIONS</p><h3>Poke</h3><p>Live market observations and isolated simulated execution across configured instruments.</p></div><span className="coverage-status">{cycle?.phase?.replaceAll("_"," ").toUpperCase() || "NOT LOADED"}</span></div>
    {!authenticated ? <div className="empty-state"><p>Sign in to configure and monitor your private Poke session.</p><button className="primary-button" onClick={onRequireAuth}>Sign in</button></div> : <>
      <div className="poke-config-controls">
        <label>Minimum market observations<input type="number" min="1" max="1000000" value={minimumObservations} onChange={e=>setMinimumObservations(e.target.value)} disabled={locked} /></label>
        <label>Minimum signal evaluations<input type="number" min="1" max="1000000" value={minimumSignalEvaluations} onChange={e=>setMinimumSignalEvaluations(e.target.value)} disabled={locked} /></label>
        <label>Session cap (minutes; 0 = continuous)<input type="number" min="0" max="1440" value={session} onChange={e=>setSession(e.target.value)} disabled={locked} /></label>
      </div>
      <div className="poke-account-tabs" role="tablist" aria-label="Poke instruments">
        {accounts.map((item, index) => <button type="button" key={index} role="tab" aria-selected={selectedAccountIndex === index} className={selectedAccountIndex === index ? "primary-button" : "secondary-button"} disabled={busy} onClick={() => setSelectedAccountIndex(index)}>{item.symbol.trim() || `Instrument ${index + 1}`} <small>{item.venue || "Choose provider"}</small></button>)}
        <button type="button" className="secondary-button" disabled={busy || locked} onClick={addAccount}>Add instrument</button>
        <button type="button" className="secondary-button" disabled={busy || locked || accounts.length <= 1} onClick={removeAccount}>Remove selected</button>
      </div>
      <div className="poke-config-controls">
        <label>Engine symbol<input value={form.symbol} onChange={e=>updateAccount("symbol",e.target.value)} disabled={locked} /></label>
        <label>Venue / provider ID<input value={form.venue} onChange={e=>updateAccount("venue",e.target.value)} disabled={locked} /></label>
        <label>Starting capital<input type="number" min="0.01" value={String(form.initial_cash)} onChange={e=>updateAccount("initial_cash",Number(e.target.value))} disabled={locked} /></label>
        <label>Entry notional<input type="number" min="0.01" value={String(form.notional_per_trade)} onChange={e=>updateAccount("notional_per_trade",Number(e.target.value))} disabled={locked} /></label>
        <label>Fee (bps; enter 0 if none)<input type="number" min="0" max="100" value={form.fee_bps < 0 ? "" : String(form.fee_bps)} onChange={e=>updateAccount("fee_bps",e.target.value.trim() ? Number(e.target.value) : -1)} disabled={locked} /></label>
        <label>Slippage (bps; enter 0 if none)<input type="number" min="0" max="100" value={form.slippage_bps < 0 ? "" : String(form.slippage_bps)} onChange={e=>updateAccount("slippage_bps",e.target.value.trim() ? Number(e.target.value) : -1)} disabled={locked} /></label>
        <label>Funding override (bps / provider interval; blank = provider schedule)<input type="number" step="any" value={form.cost_overrides?.funding_bps_per_interval == null ? "" : String(form.cost_overrides.funding_bps_per_interval)} onChange={e=>updateAccount("cost_overrides",{...form.cost_overrides,funding_bps_per_interval:e.target.value.trim()?Number(e.target.value):undefined})} disabled={locked} /></label>
        <label>Stop loss (bps; optional)<input type="number" min="0.01" max="10000" value={form.stop_loss_bps == null ? "" : String(form.stop_loss_bps)} onChange={e=>updateAccount("stop_loss_bps",e.target.value.trim() ? Number(e.target.value) : null)} disabled={locked} /></label>
        <label>Take profit (bps; optional)<input type="number" min="0.01" max="10000" value={form.take_profit_bps == null ? "" : String(form.take_profit_bps)} onChange={e=>updateAccount("take_profit_bps",e.target.value.trim() ? Number(e.target.value) : null)} disabled={locked} /></label>
        <label>Trailing stop (bps; optional)<input type="number" min="0.01" max="10000" value={form.trailing_stop_bps == null ? "" : String(form.trailing_stop_bps)} onChange={e=>updateAccount("trailing_stop_bps",e.target.value.trim() ? Number(e.target.value) : null)} disabled={locked} /></label>
        <label>Max drawdown exit (%) (optional)<input type="number" min="0.01" max="100" step="0.1" value={form.max_drawdown_pct_limit == null ? "" : String(form.max_drawdown_pct_limit)} onChange={e=>updateAccount("max_drawdown_pct_limit",e.target.value.trim() ? Number(e.target.value) : null)} disabled={locked} /></label>
        <label>Execution latency (ms)<input type="number" min="0" max="60000" value={form.execution_latency_ms == null ? "" : String(form.execution_latency_ms)} onChange={e=>updateAccount("execution_latency_ms",e.target.value.trim() ? Number(e.target.value) : undefined)} disabled={locked} /></label>
        <label>Maximum order age (ms)<input type="number" min="1000" max="86400000" value={form.max_order_age_ms == null ? "" : String(form.max_order_age_ms)} onChange={e=>updateAccount("max_order_age_ms",e.target.value.trim() ? Number(e.target.value) : undefined)} disabled={locked} /></label>
        <p className="disclaimer">Quote currency, contract multiplier, quantity increment and activity unit/threshold are resolved from validated provider instrument metadata. Missing or invalid metadata blocks Poke.</p>
        <label className="poke-checkbox"><input type="checkbox" checked={form.reinvest_profits} onChange={e=>updateAccount("reinvest_profits",e.target.checked)} disabled={locked} /> Reinvest profits</label>
      </div>
      <div className="coverage-actions">
        <button className="secondary-button" disabled={busy || locked} onClick={()=>void act("configure")}>Save configuration</button>
        <button className="primary-button" disabled={busy || locked || !valid} onClick={()=>void act("start")}>Start Poke</button>
        {cycle?.active && !cycle.paused ? <button className="secondary-button" disabled={busy} onClick={()=>void act("pause")}>Pause Poke</button> : cycle?.paused ? <button className="secondary-button" disabled={busy} onClick={()=>void act("resume")}>Resume Poke</button> : null}
        <button className="secondary-button" disabled={busy || (!cycle?.active && !cycle?.paused)} onClick={()=>void act("stop")}>Stop Poke</button>
      </div>
      <p className="disclaimer">Paper-only execution. Live execution is disabled by the server contract. No broker orders are sent. Venue, contract multiplier and quantity step must match each provider instrument.</p>
      {cycle ? <div className="live-state-grid">
        <div><span>Session cap</span><strong>{cycle.config.session_minutes === 0 ? "Until stopped" : Math.max(0,Math.ceil(cycle.phase_seconds_remaining/60)) + " min"}</strong></div>
        <div><span>Elapsed</span><strong>{Math.floor(cycle.elapsed_seconds/60)} min</strong></div>
        <div><span>Observations</span><strong>{cycle.observations}</strong></div>
        <div><span>Evaluations</span><strong>{cycle.signal_evaluations}</strong></div>
        <div><span>BUY / SELL / WAIT</span><strong>{cycle.buy_signals} / {cycle.sell_signals} / {cycle.wait_signals}</strong></div>
        <div><span>Mean alignment</span><strong>{cycle.mean_alignment?.toFixed(4) ?? "—"}</strong></div>
      </div> : null}
      {paper?.accounts?.length ? <><h4>Poke simulated account ledger</h4><div className="instrument-grid">{paper.accounts.map((a)=><article className="instrument-card" key={a.venue+":"+a.symbol}><div className="card-topline"><span>{a.symbol}</span><span>{a.venue}</span></div><h3>{money(a.equity,a.quote_currency)}</h3><p>Net P/L {money(a.net_pnl,a.quote_currency)} · realized {money(a.realized_pnl,a.quote_currency)} · unrealized {money(a.unrealized_pnl,a.quote_currency)}</p><div className="live-state-grid"><div><span>Cash</span><strong>{money(a.cash,a.quote_currency)}</strong></div><div><span>Fees</span><strong>{money(a.fees_paid,a.quote_currency)}</strong></div><div><span>Funding paid / credited</span><strong>{money(a.funding_paid,a.quote_currency)}</strong></div>{(["commission","spread","slippage","funding","initial_margin","maintenance_margin","leverage"] as const).map(key=><div key={key}><span>{key.replaceAll("_"," ")}</span><strong title={a.cost_schedule?.[key]?.source_reference ?? undefined}>{costFieldSummary(a.cost_schedule?.[key])}</strong></div>)}<div><span>Drawdown</span><strong>{a.max_drawdown_pct.toFixed(2)}%</strong></div><div><span>Drawdown exit limit</span><strong>{a.max_drawdown_pct_limit == null ? "Disabled" : `${a.max_drawdown_pct_limit.toFixed(2)}%`}</strong></div><div><span>Risk halt</span><strong>{a.risk_halt_active ? "Active" : "Clear"}</strong></div><div><span>Win rate</span><strong>{a.win_rate_pct.toFixed(1)}%</strong></div><div><span>Entries / exits</span><strong>{a.entries} / {a.exits}</strong></div><div><span>Open position</span><strong>{a.has_open_position ? "Yes" : "No"}</strong></div><div><span>Adaptive edge</span><strong>{a.adaptive_edge_status ?? "warming up"}</strong></div><div><span>Poke action</span><strong>{String(a.latest_decision_action ?? a.latest_adaptive_decision?.action ?? "neutral").toUpperCase()}</strong></div><div><span>Decision authority</span><strong>{a.latest_decision_authority ?? "none"}</strong></div><div><span>Scanner decision</span><strong title={a.latest_scanner_decision_id ?? undefined}>{a.latest_scanner_decision_id?.slice(0,16) ?? "—"}</strong></div><div><span>Last provider event</span><strong>{a.last_event_ts_ms ? new Date(a.last_event_ts_ms).toLocaleTimeString() : "—"}</strong></div><div><span>Decision reason</span><strong>{a.latest_decision_reason ?? "—"}</strong></div><div><span>Pending exit</span><strong>{a.pending_exit_reason?.replaceAll("_"," ") ?? "—"}</strong></div><div><span>Matured outcomes</span><strong>{Number(a.latest_adaptive_decision?.directional_outcomes_matured ?? 0)}</strong></div><div><span>Last simulated order</span><strong>{a.latest_order ? `${a.latest_order.side.toUpperCase()} · ${a.latest_order.status.replace(/_/g, " ")}` : "—"}</strong></div><div><span>Fill / remaining</span><strong>{a.latest_order ? `${a.latest_order.filled_quantity ?? 0} / ${a.latest_order.remaining_quantity ?? 0}` : "—"}</strong></div></div><div className="poke-cost-schedule"><h4>Transaction-cost provenance</h4>{a.cost_schedule ? getQoinCostScheduleRows(a.cost_schedule).map(row=><div className="card-topline" key={row.key}><span>{row.label} · {row.availabilityLabel} · {row.sourceLabel ?? "Unverified"} · {row.overrideLabel}</span><span>{row.valueLabel} · {row.sourceReference}</span></div>) : <p className="disclaimer">No persisted provider cost schedule is available. New entries must remain blocked.</p>}{a.funding_cost_history?.slice(-3).reverse().map(record=><div className="card-topline" key={record.event_id}><span>Funding {record.source} · {record.interval_count} interval(s)</span><span>{money(record.amount,a.quote_currency)} · {record.source_reference}</span></div>)}</div>{a.open_position ? <div className="live-state-grid"><div><span>Stop loss</span><strong>{typeof a.open_position.stop_loss_price === "number" ? Number(a.open_position.stop_loss_price).toFixed(6) : "Off"}</strong></div><div><span>Take profit</span><strong>{typeof a.open_position.take_profit_price === "number" ? Number(a.open_position.take_profit_price).toFixed(6) : "Off"}</strong></div><div><span>Trailing stop</span><strong>{typeof a.open_position.trailing_stop_price === "number" ? Number(a.open_position.trailing_stop_price).toFixed(6) : "Off"}</strong></div><div><span>Funding accrued</span><strong>{money(Number(a.open_position.funding_paid ?? 0),a.quote_currency)}</strong></div><div><span>Entry edge</span><strong>{String(a.open_position.adaptive_edge_id ?? "—")}</strong></div></div> : null}{a.order_history?.length ? <div className="poke-history"><h4>Recent order lifecycle</h4>{a.order_history.slice(-5).reverse().map(order=><div className="card-topline" key={order.order_id}><span>{order.side.toUpperCase()} · {order.status.replace(/_/g, " ")}{order.reject_reason ? ` · ${order.reject_reason.replace(/_/g, " ")}` : ""}</span><span>{Number(order.filled_quantity ?? 0).toPrecision(4)} / {Number(order.requested_quantity ?? 0).toPrecision(4)} @ {order.average_fill_price == null ? "—" : Number(order.average_fill_price).toPrecision(7)} · {new Date(order.updated_at_ms).toLocaleTimeString()}</span></div>)}</div> : null}</article>)}</div></> : <p className="disclaimer">No Poke simulated account snapshot is available yet.</p>}
      <div className="poke-history">
        <h4>Recent simulated decisions</h4>
        {pokeHistory?.decisions?.length ? pokeHistory.decisions.slice(0,5).map((item,index)=><div className="card-topline" key={String(item.event_id ?? index)}><span>{String(item.symbol ?? "Instrument")} · {String(item.action ?? "decision").toUpperCase()} · {String(item.reason ?? "reason unavailable")}</span><span>{String(item.decision_authority ?? "none")} · {Number(item.ts_ms ?? 0) > 0 ? new Date(Number(item.ts_ms)).toLocaleString() : "—"}</span></div>) : <p className="disclaimer">No persisted Poke decisions yet.</p>}
        <h4>Recent simulated trades</h4>
        {pokeHistory?.trades?.length ? pokeHistory.trades.slice(0,5).map((item,index)=><div className="card-topline" key={String(item.exit_event_id ?? index)}><span>{String(item.symbol ?? "Instrument")} · {String(item.exit_reason ?? "exit")}</span><strong>{typeof item.net_pnl === "number" ? money(item.net_pnl,String(item.quote_currency ?? "")) : "—"}</strong></div>) : <p className="disclaimer">No completed Poke trades yet.</p>}
      </div>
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
  const [pokeSession,setPokeSession]=useState<QoinPokeSessionSnapshot|null>(null);
  const [pokeBusy,setPokeBusy]=useState(false);
  const [pokeError,setPokeError]=useState("");
  const pokeHeaderRefreshSequence=useRef(0);
  const refreshPokeSession=async()=>{
    const sequence=++pokeHeaderRefreshSequence.current;
    try{
      const next=await getQoinPokeSession();
      if(sequence!==pokeHeaderRefreshSequence.current)return;
      setPokeSession(next);setPokeError("");
    }catch(error){
      if(sequence!==pokeHeaderRefreshSequence.current)return;
      setPokeSession(null);setPokeError(error instanceof Error?error.message:"Poke session status unavailable.");
    }
  };
  const verifyPokeHeaderState=async(action:"start"|"pause"|"resume"|"stop")=>{
    const next=await getQoinPokeSession();
    const confirmed=action==="start"||action==="resume"
      ? next.active && !next.paused
      : action==="pause" ? next.paused
      : !next.active && !next.paused;
    if(!confirmed)throw new Error("Poke request was accepted, but the authoritative backend snapshot does not confirm the requested state.");
    setPokeSession(next);setPokeError("");
    return next;
  };
  const startPokeFromHeader=async()=>{if(!qoinUser){requireAuthentication("Sign in to start Poke.");return;}setPokeBusy(true);setPokeError("");let pokeStarted=false;try{await startQoinPoke();pokeStarted=true;await startQoinScanner();await getQoinScannerState().then(setScannerSnapshot);await verifyPokeHeaderState("start");}catch(error){let rollbackError="";if(pokeStarted){try{await stopQoinPoke();}catch(cleanup){rollbackError=cleanup instanceof Error?cleanup.message:"Poke rollback could not be confirmed.";}}try{await Promise.all([getQoinScannerState().then(setScannerSnapshot),refreshPokeSession()]);}catch{}setPokeError([error instanceof Error?error.message:"Global Poke could not start. Check Trading Settings, selected market-data accounts and simulated accounts.",rollbackError].filter(Boolean).join(" · "));}finally{setPokeBusy(false);}};
  const pausePokeFromHeader=async()=>{if(!qoinUser)return;setPokeBusy(true);setPokeError("");try{await pauseQoinPoke();await verifyPokeHeaderState("pause");}catch(error){setPokeError(error instanceof Error?error.message:"Poke could not be paused.");}finally{setPokeBusy(false);}};
  const resumePokeFromHeader=async()=>{if(!qoinUser)return;setPokeBusy(true);setPokeError("");let pokeResumed=false;try{await resumeQoinPoke();pokeResumed=true;await startQoinScanner();await getQoinScannerState().then(setScannerSnapshot);await verifyPokeHeaderState("resume");}catch(error){let rollbackError="";if(pokeResumed){try{await pauseQoinPoke();}catch(cleanup){rollbackError=cleanup instanceof Error?cleanup.message:"Poke pause rollback could not be confirmed.";}}try{await Promise.all([getQoinScannerState().then(setScannerSnapshot),refreshPokeSession()]);}catch{}setPokeError([error instanceof Error?error.message:"Poke could not be resumed.",rollbackError].filter(Boolean).join(" · "));}finally{setPokeBusy(false);}};
  const stopPokeFromHeader=async()=>{if(!qoinUser)return;setPokeBusy(true);setPokeError("");try{await stopQoinPoke();await getQoinScannerState().then(setScannerSnapshot);await verifyPokeHeaderState("stop");}catch(error){setPokeError(error instanceof Error?error.message:"Global Poke stop could not be confirmed.");}finally{setPokeBusy(false);}};
  useEffect(()=>{if(!qoinUser){pokeHeaderRefreshSequence.current+=1;setPokeSession(null);setScannerSnapshot(null);setPokeError("");return;}let active=true;const poll=async()=>{const sequence=++pokeHeaderRefreshSequence.current;try{const next=await getQoinPokeSession();if(active&&sequence===pokeHeaderRefreshSequence.current){setPokeSession(next);setPokeError("");}}catch(error){if(active&&sequence===pokeHeaderRefreshSequence.current){setPokeSession(null);setPokeError(error instanceof Error?error.message:"Poke status unavailable.");}}try{const scanner=await getQoinScannerState();if(active&&sequence===pokeHeaderRefreshSequence.current)setScannerSnapshot(scanner);}catch{}};void poll();const timer=window.setInterval(()=>void poll(),5000);return()=>{active=false;pokeHeaderRefreshSequence.current+=1;window.clearInterval(timer);};},[qoinUser?.uid]);

  const [headerBrokerAccounts, setHeaderBrokerAccounts] = useState<QoinBrokerAccount[]>([]);
  const [expandedHeaderBrokerId, setExpandedHeaderBrokerId] = useState<string | null>(null);
  const [mobileBrokerListOpen, setMobileBrokerListOpen] = useState(false);
  const [accountOpen, setAccountOpen] = useState(false);
  const instrumentSearch = "";
  const [profileOpen, setProfileOpen] = useState(false);
  const [accountPage, setAccountPage] = useState<"profile" | "notifications" | "payments" | "settings" | "scanner" | null>(null);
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
  const pendingAccountPageRef = useRef<"profile" | "notifications" | "payments" | "settings" | "scanner" | null>(null);
  const pendingPaymentModeRef = useRef<"deposit" | "withdraw">("deposit");
  const [instruments, setInstruments] = useState<Instrument[]>([]);
  const [selected, setSelected] = useState<Instrument | null>(null);
  const [, setHistoricalMechanicsFrames] = useState<null>(null);
  const [, setMechanicsTab] = useState<"vector" | "history" | "insight">("vector");
  const [routePath, setRoutePath] = useState(() => window.location.pathname);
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
  useEffect(()=>{try{window.localStorage.setItem("qoin:explore-social:v1",JSON.stringify(exploreSocial))}catch{/* optional */}},[exploreSocial]);
  const exploreStocks = useMemo(() => buildExploreStockItems(instruments.filter(item => stockRegistrySymbols.includes(item.engineSymbol.toUpperCase()) || /equity|equities|stock|etf/i.test(String(item.market)))), [instruments, stockRegistrySymbols]);
  const forexInstruments = useMemo(() => instruments.filter((item) => /forex|foreign.?exchange|currency|\bfx\b/i.test(String(item.market) + " " + item.symbol)), [instruments]);
  const derivativeInstruments = useMemo(() => instruments.filter((item) => /derivative|future|option|perpetual|swap|index|indices|commodity/i.test([item.market, item.symbol, item.description, item.venue, item.engineVenue].join(" "))), [instruments]);
  const mobileMarketInstruments = mobileMarketTab === "Forex" ? forexInstruments : mobileMarketTab === "Stocks" ? exploreStocks : derivativeInstruments;
  const searchMatches = (item: Instrument) => `${item.name} ${item.symbol} ${item.market} ${item.venue}`.toLowerCase().includes(instrumentSearch.trim().toLowerCase());
  const filteredMobileMarketInstruments = useMemo(() => instrumentSearch.trim() ? mobileMarketInstruments.filter(searchMatches) : mobileMarketInstruments, [mobileMarketInstruments, instrumentSearch]);
  const [, setCatalogue] = useState<QoinAlgorithmCatalogue | null>(null);
  const [, setCatalogueStatus] = useState("loading");
  const [algorithmBySymbol, setAlgorithmBySymbol] = useState<Record<string,string>>({});
  const [algorithmDecisions, setAlgorithmDecisions] = useState<Record<string,QoinVectorDecision>>({});
  const selectedAlgorithmId = selected ? (algorithmBySymbol[selected.engineSymbol] === "qoin-measure-ledger-v2" ? "qoin-vector-baseline" : algorithmBySymbol[selected.engineSymbol] || "qoin-vector-baseline") : "qoin-vector-baseline";
  const [vector, setVector] = useState<QoinVectorDecision | null>(null);
  const [, setVectorLoading] = useState(false);
  const [, setVectorError] = useState("");
  const [, setVectorHistory] = useState<QoinVectorHistory[]>([]);
  const [, setRawEvents] = useState<QoinMarketEvent[]>([]);
  const [liveBySymbol, setLiveBySymbol] = useState<Record<string, { state?: QoinMarketState; decision?: QoinVectorDecision; event?: QoinStreamUpdate["event"]; updatedAtMs?: number }>>({});
  const [scannerSnapshot, setScannerSnapshot] = useState<QoinScannerSnapshot | null>(null);
  const [validatedOpportunities, setValidatedOpportunities] = useState<QoinValidatedOpportunity[]>([]);
  const [scannerActionBusy, setScannerActionBusy] = useState(false);
  const [scannerActionError, setScannerActionError] = useState("");
  const marketScanning = scannerSnapshot?.desired_state === "running" && scannerSnapshot?.status === "scanning";
  const [marketState, setMarketState] = useState<QoinMarketState | null>(null);
  const [streamStatus, setStreamStatus] = useState("disconnected");
  const [, setLastEvent] = useState<QoinStreamUpdate["event"] | null>(null);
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
        const result = await getQoinBrokerAccounts();
        if (active) setHeaderBrokerAccounts(result.items);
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
  function openAccountPage(page: "profile" | "notifications" | "payments" | "settings" | "scanner", paymentMode: "deposit" | "withdraw" = "deposit") {
    if (!qoinUser && page !== "profile") { pendingAccountPageRef.current = page; pendingPaymentModeRef.current = paymentMode; requireAuthentication(page === "payments" ? "Sign in to manage your Qoin wallet." : page === "settings" ? "Sign in to manage your trading settings." : page === "scanner" ? "Sign in to monitor and control your scanner." : "Sign in to view private research notifications."); return; }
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
  function openInstrument(item: Instrument) {
    setMechanicsTab("vector");
    if (window.matchMedia("(min-width: 1000px)").matches) {
      setSelected(item);
      return;
    }
    const path = `/app/instrument/${encodeURIComponent(instrumentSlug(item.symbol))}/vector`;
    window.history.pushState({ qoinInstrument: item.symbol, mode: "live" }, "", path);
    setRoutePath(path);
    setSelected(item);
  }
  function closeInstrument() {
    if (window.location.pathname.startsWith("/app/instrument/")) {
      window.history.replaceState({}, "", "/app");
      setRoutePath("/app");
    }
    setSelected(null);
  }
  useEffect(() => {
    const onPopState = () => setRoutePath(window.location.pathname);
    window.addEventListener("popstate", onPopState);
    return () => window.removeEventListener("popstate", onPopState);
  }, []);
  useEffect(() => {
    const match = routePath.match(/^\/app\/instrument\/([^/]+)\/vector\/?$/);
    if (!match) {
      if (!routePath.startsWith("/app/instrument/")) setSelected(null);
      return;
    }
    const slug = decodeURIComponent(match[1]).toUpperCase();
    const item = instruments.find((candidate) => instrumentSlug(candidate.symbol) === slug) || exploreStocks.find((candidate) => instrumentSlug(candidate.symbol) === slug);
    if (!item) return;
    setSelected((current) => current?.symbol === item.symbol ? current : item);
  }, [routePath, instruments, exploreStocks]);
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
          const providerLabel = inventory.account.broker_id.replace(/_/g, " ").toUpperCase();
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
      if (update.type === "archive.opportunity.updated") {
        void getQoinValidatedOpportunities().then((result) => {
          if (active) setValidatedOpportunities(result.items);
        }).catch(() => {
          // Keep the last known Archive snapshot; periodic owner-scoped refresh
          // remains the recovery path after a transient API failure.
        });
        return;
      }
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
        ...instrument, archived: true, description: detail,
        validatedDecision: opportunity.decision, validatedNetEdgeBps: opportunity.net_edge_bps,
        signalSnapshotId: opportunity.signal_snapshot_id, savedDecision: opportunity.saved_decision,
        validationEvidenceId: opportunity.validation_evidence_id,
        validationEvidenceObservedAtMs: opportunity.validation_evidence_observed_at_ms,
        validationEvidenceExpiresAtMs: opportunity.validation_evidence_expires_at_ms,
        portfolioRiskSnapshotId: opportunity.portfolio_risk_snapshot_id,
        liveTimingEligible: opportunity.live_timing_eligible === true,
        entryTimingState: opportunity.entry_timing_state, exitTimingState: opportunity.exit_timing_state,
      };
      return {
        symbol: opportunity.native_symbol, name: opportunity.native_symbol,
        market: (opportunity.market_class || "Unknown") as QoinInstrument["asset_class"],
        engineSymbol: opportunity.native_symbol, description: detail,
        venue: opportunity.venue_id, engineVenue: opportunity.venue_id, provider: opportunity.venue_id,
        providerStatus: "Validated scanner opportunity", archived: true, color: "#F0B90B", demo: false,
        validatedDecision: opportunity.decision, validatedNetEdgeBps: opportunity.net_edge_bps,
        signalSnapshotId: opportunity.signal_snapshot_id, savedDecision: opportunity.saved_decision,
        validationEvidenceId: opportunity.validation_evidence_id,
        validationEvidenceObservedAtMs: opportunity.validation_evidence_observed_at_ms,
        validationEvidenceExpiresAtMs: opportunity.validation_evidence_expires_at_ms,
        portfolioRiskSnapshotId: opportunity.portfolio_risk_snapshot_id,
        liveTimingEligible: opportunity.live_timing_eligible === true,
        entryTimingState: opportunity.entry_timing_state, exitTimingState: opportunity.exit_timing_state,
      } satisfies Instrument;
    });
    // The Archive starts with clearly marked frontend samples. They are preview
    // cards only: sample prices are never presented as provider quotes or fills.
    const ordered = [
      ...DEMO_ARCHIVE_INSTRUMENTS,
      ...instruments.filter((item) => !item.demo).map((item) => ({ ...item, archived: true })),
      ...validated,
    ];
    const merged = new Map<string, Instrument>();
    ordered.forEach((item) => {
      const key = item.engineVenue + ":" + item.engineSymbol.toUpperCase();
      if (!merged.has(key) || item.validatedDecision) merged.set(key, item);
    });
    return Array.from(merged.values());
  }, [instruments, validatedOpportunities]);
  const filteredArchived = useMemo(() => instrumentSearch.trim() ? archived.filter(searchMatches) : archived, [archived, instrumentSearch]);

  // Desktop always keeps the first visible Archive instrument loaded in Mechanics.
  // Preserve the user's selection while it remains in the filtered Archive list.
  useEffect(() => {
    if (!window.matchMedia("(min-width: 1000px)").matches) return;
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
  void VectorMap;
  void FeatureSpace;
  void DecisionTracePanel;
  void DecisionInsightPanel;
  void ResearchLedger;
  void historicalProviderId;
  void localDateTimeValue;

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
        <style>{`
          .qoin-shell > .topbar { position:relative; }
          .qoin-shell > .topbar { text-transform:none !important; }
          .qoin-shell > .topbar .header-quick-actions { display:flex; align-items:center; gap:5px; margin-left:auto; flex:0 0 auto; }
          .qoin-shell > .topbar .header-quick-action { min-height:34px; padding:0 12px; border:0; border-radius:999px; background:transparent; color:#8f8f8f; font:600 11px/1 "DM Sans",sans-serif; white-space:nowrap; cursor:pointer; }
          .qoin-shell > .topbar .header-quick-action:hover, .qoin-shell > .topbar .header-quick-action.is-current { background:#F4F6FA; color:#1D4ED8; }
          .qoin-shell > .topbar .header-quick-actions { min-width:0; }
          @media (max-width:650px) {
            .qoin-shell > .topbar .header-quick-actions { justify-content:flex-start; overflow-x:auto; overflow-y:hidden; scrollbar-width:none; }
            .qoin-shell > .topbar .header-quick-actions::-webkit-scrollbar { display:none; }
            .qoin-shell > .topbar .header-quick-action { flex:0 0 auto; }
          }
          .qoin-shell > .topbar .mobile-brokers-trigger { display:none; }
          .qoin-shell > .topbar .brand-word { text-transform:none !important; }
          .qoin-shell > .topbar .topbar-right .avatar { width:38px !important; height:38px !important; min-width:38px !important; border-radius:50% !important; overflow:hidden !important; }
          .qoin-shell > .topbar .topbar-right .avatar img { width:100%; height:100%; object-fit:cover; border-radius:50%; }
          .qoin-shell > .topbar .mobile-broker-list-popover { display:none; }
          @media (min-width:651px) {
            .qoin-shell > .topbar .header-quick-actions { margin-left:auto; }
            .qoin-shell > .topbar .topbar-right { margin-left:0 !important; }
          }
          @media (max-width:650px) {
            .qoin-shell > .topbar { box-sizing:border-box; height:100px !important; min-height:100px !important; flex-basis:100px !important; flex-wrap:wrap; align-content:flex-start; justify-content:space-between; gap:0 10px; padding:0 14px !important; }
            .qoin-shell > .topbar > .brand { order:0; height:58px; display:flex !important; align-items:center; margin:0 !important; font-size:22px !important; font-weight:750 !important; letter-spacing:-.045em !important; }
            .qoin-shell > .topbar > .brand .brand-word { display:inline-block; text-transform:none !important; }
            .qoin-shell > .topbar .header-broker-access { display:none !important; }
            .qoin-shell > .topbar .header-broker-access:has(.qoin-header-broker-connect) { display:block !important; position:absolute !important; z-index:1301; top:54px; left:12px; }
            .qoin-shell > .topbar .header-broker-access:has(.qoin-header-broker-connect) .header-broker-count,
            .qoin-shell > .topbar .header-broker-access:has(.qoin-header-broker-connect) .header-broker-names { display:none !important; }
            .qoin-shell > .topbar .header-quick-actions { order:2; display:flex; flex:0 0 100%; width:100%; height:40px; justify-content:space-between; gap:4px; margin:0; overflow:visible; }
            .qoin-shell > .topbar .header-quick-action { min-height:32px; padding:0 12px; font-size:10px; }
            .qoin-shell > .topbar .mobile-brokers-trigger { display:inline-flex; align-items:center; justify-content:center; }
            .qoin-shell > .topbar .topbar-right { order:1; display:flex !important; align-items:center; height:58px; margin-left:auto !important; }
            .qoin-shell > .topbar .topbar-right .avatar { display:flex !important; }
            .qoin-shell > .topbar .mobile-broker-list-popover { position:absolute; z-index:1300; top:calc(100% - 2px); left:12px; display:grid; width:min(280px,calc(100vw - 24px)); max-height:min(65vh,520px); gap:5px; overflow:auto; padding:12px; border:1px solid #2B3139; border-radius:12px; background:#181A20; box-shadow:0 12px 36px #0008; }
            .qoin-shell > .topbar .mobile-broker-list-heading { display:flex; align-items:center; justify-content:space-between; padding:2px 3px 7px; color:#EAECEF; }
            .qoin-shell > .topbar .mobile-broker-list-heading button,.qoin-shell > .topbar .mobile-broker-list-popover > button { min-height:34px; border:0; border-radius:7px; background:transparent; color:#EAECEF; text-align:left; padding:0 9px; }
            .qoin-shell > .topbar .mobile-broker-list-popover > button.is-authenticated { color:#F0B90B; }
            .qoin-shell > .topbar .mobile-broker-list-popover > button:hover { background:#2B3139; }
          }
        `}</style>

        <div className="topbar-main-row">
          <a className="brand" href="/" aria-label="Qoin home"><span className="brand-word">Qoin</span></a>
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
          <nav className="header-quick-actions" aria-label="primary navigation and actions">
            <button type="button" className="header-quick-action mobile-brokers-trigger" aria-expanded={mobileBrokerListOpen} onClick={() => setMobileBrokerListOpen(value => !value)}>brokers</button>
            <button type="button" className="header-quick-action mobile-primary-poke" onClick={() => void (pokeSession?.paused ? resumePokeFromHeader() : startPokeFromHeader())} disabled={pokeBusy || Boolean(pokeSession?.active && !pokeSession?.paused)}>{pokeBusy?"working…":pokeSession?.paused?"resume poke":pokeSession?.active?"poke active":"poke"}</button>
            <button type="button" className="header-quick-action mobile-primary-live" onClick={() => openAccountPage("settings")}>live</button>
            <button type="button" className="header-quick-action mobile-primary-scanner" onClick={() => openAccountPage("scanner")}>scanner</button>
          </nav>
          {qoinUser ? <section className="qoin-poke-status" aria-live="polite" style={{position:"absolute",zIndex:1300,top:"calc(100% + 8px)",right:12,width:"min(340px,94vw)",padding:14,background:"#181A20",border:"1px solid #2B3139",borderRadius:12,boxShadow:"0 12px 36px rgba(0,0,0,.45)"}}>
            <div style={{display:"flex",justifyContent:"space-between",alignItems:"center",gap:10}}><strong>Poke</strong><span>{pokeSession?.paused?"paused":pokeSession?.active?"running":"stopped"}</span></div>
            <p style={{fontSize:12,opacity:.75,margin:"8px 0"}}>{pokeSession?.accounts?.length ?? 0} configured simulated instrument accounts · live execution disabled</p><p style={{fontSize:12,opacity:.75,margin:"0 0 8px"}}>Scanner {scannerSnapshot?.status?.replaceAll("_"," ") || "status unavailable"} · {scannerSnapshot?.instruments_observed ?? 0} instruments observed · {scannerSnapshot?.active_opportunities ?? 0} active opportunities{scannerSnapshot?.lease_expired ? " · worker lease expired" : ""}</p>
            {pokeError?<p role="alert" style={{fontSize:12}}>{pokeError}</p>:null}
            {pokeSession?.paused ? <><button type="button" className="broker-select" onClick={()=>void resumePokeFromHeader()} disabled={pokeBusy}>resume Poke</button><button type="button" className="broker-select" onClick={()=>void stopPokeFromHeader()} disabled={pokeBusy}>stop Poke</button></> : pokeSession?.active ? <><button type="button" className="broker-select" onClick={()=>void pausePokeFromHeader()} disabled={pokeBusy}>pause Poke</button><button type="button" className="broker-select" onClick={()=>void stopPokeFromHeader()} disabled={pokeBusy}>stop Poke</button></> : <button type="button" className="broker-select" onClick={()=>void startPokeFromHeader()} disabled={pokeBusy}>start Poke</button>}
          </section>:null}
          {mobileBrokerListOpen ? <section className="mobile-broker-list-popover" aria-label="broker list">
            <div className="mobile-broker-list-heading"><strong>brokers</strong><button type="button" onClick={() => setMobileBrokerListOpen(false)} aria-label="close broker list">×</button></div>
            {BROKER_DIRECTORY_PREVIEW.map(broker => {
              const authenticated = authenticatedHeaderBrokerIds.has(broker.id.toLowerCase());
              return <button type="button" key={broker.id} className={authenticated ? "is-authenticated" : "is-unauthenticated"} onClick={() => {
                setMobileBrokerListOpen(false);
                if (authenticated) { setExpandedHeaderBrokerId(null); return; }
                if (!qoinUser) { setAuthPromptReason("Sign in before connecting a broker account."); setAuthPromptOpen(true); return; }
                setExpandedHeaderBrokerId(broker.id);
              }}>{broker.name}</button>;
            })}
          </section> : null}
          <div className="topbar-right"><button type="button" className="header-notifications" aria-label="Notifications" onClick={() => openAccountPage("notifications")}>🔔</button><button className="avatar" aria-label="Account menu" aria-expanded={accountOpen} onClick={() => setAccountOpen((value) => !value)}><img src={qoinUser?.photoURL || QOIN_DEFAULT_AVATAR_URL} alt="" referrerPolicy="no-referrer" /></button>{isTauriDesktop && <div className="qoin-native-window-actions" role="group" aria-label="Window controls"><button type="button" aria-label="Minimize Qoin" title="Minimize" onClick={() => { void minimizeDesktopWindow(); }}>−</button><button type="button" aria-label="Maximize or restore Qoin" title="Maximize / restore" onClick={() => { void toggleDesktopWindowSize(); }}>□</button><button type="button" className="qoin-native-close" aria-label="Close Qoin" title="Close" onClick={() => { void closeDesktopWindow(); }}>×</button></div>}</div>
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
            <div className="qoin-profile-name"><h2>{qoinUser?.displayName || (qoinUser ? "Qoin member" : "John Doe")}</h2><p>{qoinUser?.email || (qoinUser ? "Email unavailable" : "@guest_fan")}</p><span className={qoinUser ? "profile-status-member" : "profile-status-guest"}>{qoinUser ? "Verified account" : "GUEST ACCOUNT"}</span></div>
          </div>
          {!qoinUser && <button className="qoin-profile-join" onClick={() => requireAuthentication("Create or sign in to your Qoin account.")}>Sign in / Join</button>}
          {qoinUser && <div className="account-page-actions"><button className="secondary-button" onClick={() => { void signOutQoinUser().then(() => { setAccountPage(null); setAuthError(""); }).catch((error: unknown) => setAuthError(error instanceof Error ? error.message : "Sign out failed. Try again.")); }}>Sign out</button></div>}
        </section>
        <section className="qoin-profile-grid">
          <div className="account-page-card qoin-profile-card"><p className="eyebrow">IDENTITY</p><div className="qoin-profile-detail"><span>Display name</span><strong>{qoinUser?.displayName || (qoinUser ? "Not set" : "John Doe")}</strong></div><div className="qoin-profile-detail"><span>Username</span><strong>{qoinUser ? "Not set" : "@guest_fan"}</strong></div><div className="qoin-profile-detail"><span>Account status</span><strong>{qoinUser ? "Verified member" : "Guest · browsing Qoin"}</strong></div></div>
          <div className="account-page-card qoin-profile-card"><p className="eyebrow">ABOUT</p><div className="qoin-profile-detail"><span>Location</span><strong>{qoinUser ? "Not provided" : "Kenya"}</strong></div><div className="qoin-profile-detail"><span>Phone</span><strong>{qoinUser ? "Not provided" : "Not set"}</strong></div><div className="qoin-profile-detail"><span>Biography</span><strong>{qoinUser ? "No biography added" : "Browsing Qoin markets, research and community updates."}</strong></div><div className="qoin-profile-detail"><span>Occupation <small>Sample profile</small></span><strong>{qoinUser ? "Not provided" : "Independent market researcher"}</strong></div><div className="qoin-profile-detail"><span>Experience <small>Sample profile</small></span><strong>{qoinUser ? "Not provided" : "3 years"}</strong></div><div className="qoin-profile-detail"><span>Primary markets <small>Sample profile</small></span><strong>{qoinUser ? "Not provided" : "Forex · Equities · Indices"}</strong></div></div>
          <div className="account-page-card qoin-profile-card"><p className="eyebrow">COMMUNITY</p><div className="qoin-profile-detail"><span>Community</span><strong>{qoinUser ? "Qoin" : "Arsenal"}</strong></div><div className="qoin-profile-detail"><span>Community membership</span><strong>{qoinUser ? "Not linked" : "Displayed interest · sample profile"}</strong></div><div className="qoin-profile-detail"><span>Community activity</span><strong>Not available for this guest preview</strong></div></div>
          <div className="account-page-card qoin-profile-card"><p className="eyebrow">ACCOUNT</p><div className="qoin-profile-detail"><span>Account type</span><strong>{qoinUser ? "Registered member" : "Guest session"}</strong></div><div className="qoin-profile-detail"><span>Account ID</span><strong>{qoinUser?.uid || "No registered account ID"}</strong></div><div className="qoin-profile-detail"><span>Created</span><strong>{qoinUser ? "See account authentication details" : "No registered account · preview session"}</strong></div><div className="qoin-profile-detail"><span>Profile visibility</span><strong>{qoinUser ? "Account privacy settings" : "Public profile preview"}</strong></div></div>
          <div className="account-page-card qoin-profile-card"><p className="eyebrow">ACCESS & TRADING</p><div className="qoin-profile-detail"><span>Research access</span><strong>Public market and Archive browsing</strong></div><div className="qoin-profile-detail"><span>Trading access</span><strong>{qoinUser ? "Subject to account permissions" : "Sign in required · no live trading"}</strong></div><div className="qoin-profile-detail"><span>Paper trading</span><strong>{qoinUser ? "Account eligibility applies" : "Sign in required to save sessions"}</strong></div><div className="qoin-profile-detail"><span>Broker connections</span><strong>{qoinUser ? "Manage in broker settings" : "None connected"}</strong></div><div className="qoin-profile-detail"><span>Private account services</span><strong>{qoinUser ? "Available by account permissions" : "Unavailable to guests"}</strong></div></div>
          <div className="account-page-card qoin-profile-card"><p className="eyebrow">ACTIVITY</p><div className="qoin-profile-detail"><span>Current status</span><strong>{qoinUser ? "Member session" : "Browsing Qoin"}</strong></div><div className="qoin-profile-detail"><span>Recent activity</span><strong>{qoinUser ? "Open your account activity" : "No guest activity history is saved"}</strong></div><div className="qoin-profile-detail"><span>Saved research</span><strong>{qoinUser ? "View your Archive" : "Not saved to a guest account"}</strong></div><div className="qoin-profile-detail"><span>Last active</span><strong>{qoinUser ? "Available in account activity" : "Not recorded for public preview"}</strong></div></div>
          <div className="account-page-card qoin-profile-card"><p className="eyebrow">PREFERENCES & PRIVACY</p><div className="qoin-profile-detail"><span>Market notifications</span><strong>{qoinUser ? (notificationPreferences?.market_alerts ? "On" : "Off / not loaded") : "Not saved for guest sessions"}</strong></div><div className="qoin-profile-detail"><span>Security notifications</span><strong>{qoinUser ? (notificationPreferences?.security_alerts ? "On" : "Off / not loaded") : "Not available to guests"}</strong></div><div className="qoin-profile-detail"><span>System notifications</span><strong>{qoinUser ? (notificationPreferences?.system_alerts ? "On" : "Off / not loaded") : "Not saved for guest sessions"}</strong></div><div className="qoin-profile-detail"><span>Privacy controls</span><strong>{qoinUser ? "Manage in account settings" : "Public preview · no private profile settings"}</strong></div></div>
        </section>
        {!qoinUser ? <>
          <section className="account-page-card qoin-profile-guest-note">
            <p className="eyebrow">GUEST PROFILE</p>
            <h2>Browsing Qoin as a guest</h2>
            <p>This preview gives visitors a visible Qoin identity and access to public market discovery, Archive browsing and community previews. It is not a registered account and does not create a persistent personal history.</p>
          </section>
          <section className="account-page-card qoin-profile-guest-note">
            <p className="eyebrow">PROFILE ACCESS</p>
            <h2>Make this profile yours</h2>
            <p>Sign in or join Qoin to add and save your real profile details, account creation record, preferences, research activity, paper-trading sessions and broker connections. Guest sample fields are illustrative and are not verified personal information.</p>
            <div className="account-page-actions">
              <button className="secondary-button" onClick={() => requireAuthentication("Sign in to access your Qoin account features.")}>Sign in</button>
              <button className="qoin-profile-join" onClick={() => requireAuthentication("Create your personal Qoin account.")}>Join Qoin</button>
              <button className="secondary-button" onClick={() => { setAccountPage(null); goToHomeSlide("Archive"); }}>View Archive</button>
            </div>
          </section>
        </> : <>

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
          {(["market_data", "funding", "withdrawal", "portfolio_reporting"] as const).map(purpose => {
            const labels: Record<typeof purpose, string> = {
              market_data: "Market data", funding: "Funding",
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
        </main> : accountPage === "scanner" ? <main className="qoin-account-page qoin-scanner-page">
          <div className="account-page-heading"><div><p className="eyebrow">MARKET DISCOVERY</p><h1>Scanner</h1><p>Monitor your server-side scanner, its worker lease and validated market opportunities.</p></div><div className="account-page-actions"><button className="secondary-button" onClick={() => setAccountPage(null)}>Back to research</button><button className="secondary-button" onClick={() => openAccountPage("settings")}>Scanner settings</button></div></div>
          <section className="account-page-card">
            <div className="coverage-heading"><div><h2>Scanner control</h2><p>Scanning discovers and validates opportunities. It does not authorize or submit live orders.</p></div><span className="coverage-status">{scannerSnapshot?.status?.replaceAll("_"," ") || "not loaded"}</span></div>
            <div className="live-state-grid">
              <div><span>Desired state</span><strong>{scannerSnapshot?.desired_state || "—"}</strong></div>
              <div><span>Worker</span><strong>{scannerSnapshot?.scanner_worker || scannerSnapshot?.worker_instance || "—"}</strong></div>
              <div><span>Active opportunities</span><strong>{scannerSnapshot?.active_opportunities ?? 0}</strong></div>
              <div><span>Instruments observed</span><strong>{scannerSnapshot?.instruments_observed ?? "—"}</strong></div>
              <div><span>Fresh market checks</span><strong>{scannerSnapshot?.fresh_market_checks ?? "—"}</strong></div>
              <div><span>Worker lease</span><strong>{scannerSnapshot?.lease_expired ? "expired" : scannerSnapshot?.lease_expires_at_ms ? new Date(scannerSnapshot.lease_expires_at_ms).toLocaleTimeString() : "—"}</strong></div>
              <div><span>Last cycle</span><strong>{scannerSnapshot?.last_cycle_at_ms ? new Date(scannerSnapshot.last_cycle_at_ms).toLocaleString() : "—"}</strong></div>
              <div><span>Execution</span><strong>{scannerSnapshot?.execution_enabled ? "enabled by server" : "disabled"}</strong></div>
            </div>
            {scannerSnapshot?.message ? <p className="account-page-status">{scannerSnapshot.message}</p> : null}
            <div className="account-page-actions">
              <button className="primary-button" disabled={!qoinUser || scannerActionBusy || scannerSnapshot?.desired_state === "running"} onClick={() => {setScannerActionBusy(true);setScannerActionError("");void startQoinScanner().then(setScannerSnapshot).catch(error=>setScannerActionError(error instanceof Error?error.message:"Scanner start request failed.")).finally(()=>setScannerActionBusy(false));}}>{scannerActionBusy ? "Working…" : "Start scanner"}</button>
              <button className="secondary-button" disabled={!qoinUser || scannerActionBusy || scannerSnapshot?.desired_state !== "running"} onClick={() => {setScannerActionBusy(true);setScannerActionError("");void stopQoinScanner().then(setScannerSnapshot).catch(error=>setScannerActionError(error instanceof Error?error.message:"Scanner stop request failed.")).finally(()=>setScannerActionBusy(false));}}>Stop scanner</button>
            </div>
            {scannerActionError ? <p className="account-page-status" role="alert">{scannerActionError}</p> : null}
            <p className="disclaimer">Start requires saved scanner settings, selected instruments, phase durations and an eligible Market Data account selection. An optional Live Trading account selection enables owner-specific cost/risk validation and Archive promotion. Scanner Start never activates Live; broker orders require a separately authorized server-side Live session and final risk checks.</p>
          </section>
          <section className="account-page-card">
            <div className="coverage-heading"><div><h2>Validated opportunities</h2><p>Owner-scoped, fresh opportunities that passed validation, cost and risk gates.</p></div><span className="coverage-status">{validatedOpportunities.length} available</span></div>
            {validatedOpportunities.length ? <div className="account-notification-list">{validatedOpportunities.map(item=><article className="account-notification-item" key={item.venue_id+":"+item.native_symbol+":"+item.signal_ts_ms}><div className="account-notification-meta"><span>{item.market_class || "MARKET"} · {item.venue_id}</span><time>{new Date(item.validated_at_ms).toLocaleString()}</time></div><h3>{item.native_symbol} · {item.decision}</h3><p>Net edge {item.net_edge_bps.toFixed(2)} bps · gross {item.gross_edge_bps.toFixed(2)} bps · spread {item.spread_cost_bps.toFixed(2)} bps · commission {item.commission_cost_bps.toFixed(2)} bps · slippage {item.slippage_cost_bps.toFixed(2)} bps</p><small>Live timing: {item.live_timing_eligible ? "eligible" : item.exit_timing_state === "exit_required" ? "exit required" : item.entry_timing_state === "not_eligible" ? "not eligible" : "pending"} · entry {item.entry_timing_state || "pending"} · exit {item.exit_timing_state || "pending"} · execution authorized: no · expires {new Date(item.expires_at_ms).toLocaleString()}</small></article>)}</div> : <div className="empty-state"><strong>No validated opportunities currently available.</strong><p>Only current, risk-approved opportunities appear here. This is not evidence that the whole market has been covered.</p></div>}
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
            <section className="qoin-home-slide qoin-list-view" aria-label="Archive" onScroll={(event) => { if (event.target === event.currentTarget) reportHomeScroll(event.currentTarget); }}>
              {filteredArchived.length ? <div className="instrument-list">{filteredArchived.map((item) => { const id = "archive:" + item.engineVenue + ":" + item.symbol.toUpperCase(); return <InstrumentCard key={item.engineVenue + ":" + item.symbol} item={item} onOpen={() => openInstrument(item)} live={{ ...liveBySymbol[item.engineSymbol.toUpperCase()], decision: algorithmDecisions[item.engineSymbol.toUpperCase()] || liveBySymbol[item.engineSymbol.toUpperCase()]?.decision }} social={exploreSocial[id]} onLike={() => toggleExploreLike(id)} onDiscuss={() => openExploreComments(id,item.symbol,item.name)} archiveFeatures showValidatedOpportunity />; })}</div> : <div className="empty-state" role="status"><strong>{registryLoading ? "Loading live instruments…" : "No live instruments are currently available."}</strong><p>{registryLoading ? "Qoin is retrieving the public market catalogue." : registryError || "The public instrument catalogue is temporarily unavailable. No sample instruments are shown."}</p></div>}

            </section>
            <section className="qoin-home-slide qoin-explore-slide" aria-label={mobileMarketTab + " instruments"} onScroll={(event) => { if (event.target === event.currentTarget) reportHomeScroll(event.currentTarget); }}>
              <div className="instrument-list">
                {filteredMobileMarketInstruments.length ? filteredMobileMarketInstruments.map((item) => {
                  const id = "market:" + item.symbol.toUpperCase();
                  return <InstrumentCard key={item.symbol} item={item} onOpen={() => openInstrument(item)} sector={mobileMarketTab === "Forex" ? "Foreign exchange" : mobileMarketTab === "Stocks" ? "Equities" : "Derivatives"} social={exploreSocial[id]} onLike={() => toggleExploreLike(id)} onDiscuss={() => openExploreComments(id,item.symbol,item.name)} live={{ ...liveBySymbol[item.engineSymbol.toUpperCase()], decision: algorithmDecisions[item.engineSymbol.toUpperCase()] || liveBySymbol[item.engineSymbol.toUpperCase()]?.decision }} />;
                }) : <p className="qoin-list-empty">{registryLoading ? "Loading " + mobileMarketTab.toLowerCase() + " registry…" : registryError ? registryError :  (instrumentSearch.trim() ? "No instruments match your search." : "No " + mobileMarketTab.toLowerCase() + " instruments are currently listed in the market registry.")}</p>}
              </div>
            </section>
          </div>
        </main>}
        <aside className="desktop-profile-column" aria-label="Profile">
          <div className="desktop-profile-identity">
            <div className="desktop-profile-copy">
              <strong>{qoinUser?.displayName || "Guest"}</strong>
              <span>{qoinUser?.email || "Not signed in"}</span>
            </div>
          </div>
          {qoinUser ? <div className="desktop-profile-details">
            <div><span>Account</span><strong>{qoinUser.displayName || "Qoin member"}</strong></div>
            <div><span>Email</span><strong>{qoinUser.email || "Not set"}</strong></div>
            <div><span>Account ID</span><strong>{qoinUser.uid}</strong></div>
            <div><span>Account type</span><strong>Registered member</strong></div>
            <div><span>Profile</span><strong>Manage personal details</strong></div>
          </div> : <div className="desktop-profile-details">
            <div><span>Username</span><strong>@guest_fan</strong></div>
            <div><span>Account status</span><strong>Guest · Browsing Qoin</strong></div>
            <div><span>Location</span><strong>Kenya</strong></div>
            <div><span>Community</span><strong>Arsenal · sample profile</strong></div>
            <div><span>Occupation</span><strong>Independent market researcher · sample</strong></div>
            <div><span>Experience</span><strong>3 years · sample</strong></div>
            <div><span>Primary markets</span><strong>Forex · Equities · Indices · sample</strong></div>
            <div><span>Phone / biography</span><strong>Not set / sample bio on profile</strong></div>
            <div><span>Profile visibility</span><strong>Public preview</strong></div>
            <div><span>Research access</span><strong>Public browsing</strong></div>
            <div><span>Trading / paper trading</span><strong>Sign-in required</strong></div>
            <div><span>Broker connections</span><strong>None connected</strong></div>
            <div><span>Account creation</span><strong>No registered account</strong></div>
            <div><span>Activity history</span><strong>Not saved for guest sessions</strong></div>
            <div><span>Notifications / privacy</span><strong>Not saved · public preview</strong></div>
            <button className="secondary-button" onClick={() => openAccountPage("profile")}>Open full guest profile</button>
          </div>}
        </aside>
        <aside className="desktop-archive-column" aria-label="Archive">
          <div className="desktop-archive-list">
             {filteredArchived.length ? filteredArchived.map((item) => { const id = "archive:" + item.engineVenue + ":" + item.symbol.toUpperCase(); return <InstrumentCard key={item.engineVenue + ":" + item.symbol} item={item} onOpen={() => openInstrument(item)} live={{ ...liveBySymbol[item.engineSymbol.toUpperCase()], decision: algorithmDecisions[item.engineSymbol.toUpperCase()] || liveBySymbol[item.engineSymbol.toUpperCase()]?.decision }} social={exploreSocial[id]} onLike={() => toggleExploreLike(id)} onDiscuss={() => openExploreComments(id,item.symbol,item.name)} archiveFeatures showValidatedOpportunity />; }) : <p className="qoin-list-empty">{instrumentSearch.trim() ? "No instruments match your search." : "No archived instruments yet. Browse Forex, Stocks or Derivatives to explore available markets."}</p>}
          </div>
        </aside>
        <section className="desktop-mechanics-dock" aria-label="Mechanics">
          {selected ? <MechanicsScreen decision={vector} marketState={marketState} streamStatus={streamStatus} symbol={selected.symbol} instrumentId={selected.engineSymbol} market={selected.market} name={selected.name} provider={selected.provider} venue={selected.venue} demo={selected.demo} demoPrice={selected.demoPrice} onBack={closeInstrument} /> : (
            <div className="desktop-mechanics-empty" aria-hidden="true" />
          )}
        </section>
      </div>


      {/* Mobile web market destinations live only in the bottom floating dock. Desktop uses its main workspace navigation. */}



      <nav className="floating-navigation" aria-label="Market navigation">
        <button type="button" className={"floating-nav-item " + (tab === "Archive" ? "active" : "")} aria-label="Archive" aria-current={tab === "Archive" ? "page" : undefined} onClick={() => { setAccountPage(null); goToHomeSlide("Archive"); closeInstrument(); }}>
          <svg className="floating-nav-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="M3 7h18v13H3z"/><path d="M2 4h20v3H2z"/><path d="M9 11h6"/></svg>
          <span className="floating-nav-label">Archive</span>
        </button>
        <button type="button" className={"floating-nav-item " + (tab === "Explore" && mobileMarketTab === "Forex" ? "active" : "")} aria-label="Forex" aria-current={tab === "Explore" && mobileMarketTab === "Forex" ? "page" : undefined} onClick={() => { setAccountPage(null); setMobileMarketTab("Forex"); goToHomeSlide("Explore"); closeInstrument(); }}>
          <svg className="floating-nav-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="M4 8h15"/><path d="m15 4 4 4-4 4"/><path d="M20 16H5"/><path d="m9 12-4 4 4 4"/></svg>
          <span className="floating-nav-label">Forex</span>
        </button>
        <button type="button" className={"floating-nav-item " + (tab === "Explore" && mobileMarketTab === "Stocks" ? "active" : "")} aria-label="Stocks" aria-current={tab === "Explore" && mobileMarketTab === "Stocks" ? "page" : undefined} onClick={() => { setAccountPage(null); setMobileMarketTab("Stocks"); goToHomeSlide("Explore"); closeInstrument(); }}>
          <svg className="floating-nav-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="M3 20V4"/><path d="M3 20h18"/><path d="m6 15 4-4 3 2 5-7"/></svg>
          <span className="floating-nav-label">Stocks</span>
        </button>
        <button type="button" className={"floating-nav-item " + (tab === "Explore" && mobileMarketTab === "Derivatives" ? "active" : "")} aria-label="Derivatives" aria-current={tab === "Explore" && mobileMarketTab === "Derivatives" ? "page" : undefined} onClick={() => { setAccountPage(null); setMobileMarketTab("Derivatives"); goToHomeSlide("Explore"); closeInstrument(); }}>
          <svg className="floating-nav-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="m12 3 9 5-9 5-9-5 9-5Z"/><path d="m3 12 9 5 9-5"/><path d="m3 16 9 5 9-5"/></svg>
          <span className="floating-nav-label">Derivatives</span>
        </button>
      </nav>

      {selected && !window.matchMedia("(min-width: 1000px)").matches ? <MechanicsScreen decision={vector} marketState={marketState} streamStatus={streamStatus} symbol={selected.symbol} instrumentId={selected.engineSymbol} market={selected.market} name={selected.name} demo={selected.demo} demoPrice={selected.demoPrice} onBack={closeInstrument} /> : null}

      {commentsTarget ? createPortal(<div className="qoin-comments-backdrop" data-modal-zone={commentsTarget.id.startsWith("archive:") ? "archive" : "market"} role="presentation" onMouseDown={e=>{if(e.target===e.currentTarget)setCommentsTarget(null)}}>
       <section className="qoin-comments-surface" role="dialog" aria-modal="true" aria-labelledby="qoin-comments-title">
        <header className="qoin-comments-header"><button type="button" className="qoin-comments-back" aria-label="Back to Explore" onClick={() => setCommentsTarget(null)}>←</button><div><p className="eyebrow">{commentsTarget.symbol}</p><h2 id="qoin-comments-title">Comments · {commentsTarget.name}</h2></div><button type="button" className="qoin-comments-close" aria-label="Close comments" onClick={()=>setCommentsTarget(null)}>×</button></header>
        <div className="qoin-comments-list">{(exploreSocial[commentsTarget.id]?.comments||[]).length?(exploreSocial[commentsTarget.id]?.comments||[]).map(c=><article className="qoin-comment" key={c.id}><div><strong>{c.author}</strong><time>{new Date(c.createdAt).toLocaleString()}</time></div><p>{c.body}</p></article>):<div className="qoin-comments-empty"><strong>No comments yet</strong><p>Be the first to join this discussion.</p></div>}</div>
        <form className="qoin-comment-composer" onSubmit={e=>{e.preventDefault();submitExploreComment()}}><textarea value={commentDraft} onChange={e=>setCommentDraft(e.target.value)} placeholder="Message…" rows={1} maxLength={1200} aria-label="Write a comment"/><button type="submit" className="qoin-comment-send" aria-label="Send comment" title="Send comment" disabled={!commentDraft.trim()}><span aria-hidden="true">➤</span></button></form>
       </section></div>, document.body) : null}
    </div>
  );
}
