import { useEffect, useMemo, useRef, useState } from "react";
import type { CSSProperties } from "react";
import { createPortal } from "react-dom";
import { formatMechanicsMeasure, mechanicsMeasure, getQoinDecisionExecutionAttempts, formatDecisionExecutionOutcome, getQoinAdaptiveTemporalHistory, type QoinAdaptiveTemporalEvent, type QoinTemporalCalibration, type QoinEdgeLifecycleObservation, type QoinDecisionExecutionAttempt, type QoinVectorDecision, type QoinMarketState, type QoinReplayFrame } from "@qoin/core";
import TradingChart from "./TradingChart";
import "./VectorFieldMechanics.css";

function getMechanicsModalOwnerStyle(): Record<string, string> {
  if (typeof window === "undefined" || window.innerWidth < 1100) return {};
  const owner = document.querySelector<HTMLElement>(".desktop-mechanics-dock");
  if (!owner) return {};
  const rect = owner.getBoundingClientRect();
  if (rect.width <= 0 || rect.height <= 0) return {};
  return {
    "--fs-modal-owner-left": `${Math.round(rect.left)}px`,
    "--fs-modal-owner-width": `${Math.round(rect.width)}px`,
  };
}

type Props = {
  decision: QoinVectorDecision | null;
  marketState?: QoinMarketState | null;
  streamStatus: string;
  symbol: string;
  instrumentId?: string;
  market: string;
  name: string;
  provider?: string;
  venue?: string;
  demo?: boolean;
  demoPrice?: number;
  onBack: () => void;
};
type Vec3 = [number, number, number];
type Domain = { key: string; name: string; short: string; feeders: string[] };
type SceneNode = { id: string; label: string; point: Vec3; kind: "main" | "center" | "feeder"; radius: number; measure?: number | null; sign?: number };
type SceneEdge = { from: number; to: number; strength?: number; terminal?: boolean };
function terminalOutcome(decision: QoinVectorDecision | null, marketProfile: "forex" | "stocks" | "derivatives"): string | null {
  const mechanics = decision?.market_mechanics;
  const profileDecision = mechanics?.profile === marketProfile ? mechanics.decision : null;
  const action = profileDecision ?? mechanics?.decision ?? decision?.decision;
  const normalized = String(action ?? "").trim().toUpperCase();
  return normalized === "BUY" || normalized === "SELL" ? normalized : null;
}

const MARKET_DOMAINS: Record<"forex" | "stocks" | "derivatives", Domain[]> = {
  forex: [
    { key: "order_flow_imbalance", name: "Order Flow Imbalance", short: "Order flow", feeders: ["Aggressor buy volume", "Aggressor sell volume", "Signed tick volume", "Trade-size imbalance", "Quote-side pressure", "Cumulative tick delta"] },
    { key: "liquidity_spread", name: "Liquidity & Spread", short: "Liquidity", feeders: ["Bid depth", "Ask depth", "Bid-ask spread", "Spread widening", "Quote replenishment", "Quote withdrawal"] },
    { key: "realized_volatility", name: "Realized Volatility", short: "Volatility", feeders: ["EWMA returns", "Average true range", "Intraday range", "Return dispersion", "Volatility regime", "Volatility shock"] },
    { key: "rate_differential", name: "Rate Differential", short: "Rate differential", feeders: ["Base policy rate", "Quote policy rate", "Rate spread", "Rate-spread change", "Short-term yield spread", "Forward-rate repricing"] },
    { key: "macro_divergence", name: "Macro Divergence", short: "Macro", feeders: ["Inflation surprise gap", "Growth surprise gap", "Employment surprise gap", "Central-bank repricing", "Risk sentiment", "Macro event shock"] },
    { key: "session_momentum", name: "Session Momentum", short: "Session", feeders: ["Asia session return", "London session return", "New York session return", "Session range expansion", "Session overlap flow", "Time-of-day liquidity"] },
    { key: "currency_risk_pressure", name: "Currency & Risk Pressure", short: "Currency pressure", feeders: ["Currency basket strength", "Cross-pair confirmation", "Safe-haven demand", "Risk-on/risk-off shift", "Correlated pair flow", "Carry unwind pressure"] },
  ],
  stocks: [
    { key: "equity_order_flow", name: "Equity Order Flow", short: "Order flow", feeders: ["Aggressor buy volume", "Aggressor sell volume", "Signed share volume", "Trade-size imbalance", "Block trade activity", "Cumulative volume delta"] },
    { key: "market_depth_liquidity", name: "Market Depth & Liquidity", short: "Liquidity", feeders: ["Bid depth", "Ask depth", "Quoted spread", "Effective spread", "Depth replenishment", "Liquidity withdrawal"] },
    { key: "realized_volatility", name: "Realized Volatility", short: "Volatility", feeders: ["EWMA returns", "Intraday range", "Overnight gap", "Return dispersion", "Volatility regime", "Volatility shock"] },
    { key: "earnings_revisions", name: "Earnings & Revisions", short: "Earnings", feeders: ["EPS surprise", "Revenue surprise", "Forward EPS revisions", "Guidance revisions", "Estimate dispersion", "Earnings drift"] },
    { key: "valuation_pressure", name: "Valuation Pressure", short: "Valuation", feeders: ["Forward P/E deviation", "Price-to-sales deviation", "Free-cash-flow yield", "Valuation percentile", "Multiple expansion", "Multiple compression"] },
    { key: "sector_relative_strength", name: "Sector Relative Strength", short: "Sector strength", feeders: ["Stock versus sector return", "Sector breadth", "Industry momentum", "Benchmark-relative return", "Relative volume", "Leadership rotation"] },
    { key: "institutional_short_flow", name: "Institutional & Short Flow", short: "Positioning", feeders: ["Institutional net flow", "ETF creation/redemption", "Short interest change", "Borrow utilization", "Insider transaction flow", "Ownership concentration"] },
  ],
  derivatives: [
    { key: "open_interest_change", name: "Open Interest Change", short: "Open interest", feeders: ["Current open interest", "Absolute OI change", "Relative OI change", "Price-OI divergence", "Position build-up", "Position reduction"] },
    { key: "funding_pressure", name: "Funding Pressure", short: "Funding", feeders: ["Current funding rate", "Funding acceleration", "Funding persistence", "Long-side carry", "Short-side carry", "Funding divergence"] },
    { key: "liquidation_pressure", name: "Liquidation Pressure", short: "Liquidations", feeders: ["Long liquidations", "Short liquidations", "Liquidation intensity", "Long-side cascade", "Short-side cascade", "Forced-flow imbalance"] },
    { key: "options_implied_volatility", name: "Options Implied Volatility", short: "Implied volatility", feeders: ["At-the-money IV", "IV term structure", "IV skew", "Volatility-of-volatility", "IV versus realized vol", "Volatility risk premium"] },
    { key: "put_call_pressure", name: "Put/Call Pressure", short: "Put/call", feeders: ["Put-call volume ratio", "Put-call OI ratio", "Call-side demand", "Put-side demand", "25-delta risk reversal", "Options volume imbalance"] },
    { key: "futures_basis_carry", name: "Futures Basis & Carry", short: "Basis", feeders: ["Spot-futures basis", "Annualized basis", "Basis change", "Calendar spread", "Perpetual premium", "Cross-venue basis"] },
    { key: "derivative_order_flow", name: "Derivative Order Flow", short: "Order flow", feeders: ["Aggressor buy volume", "Aggressor sell volume", "Signed contract volume", "Trade-size imbalance", "Quote-side pressure", "Cumulative volume delta"] },
  ],
};

type HierarchyFeederView = {
  key: string;
  mainstream_key: string;
  status: "available" | "missing" | "stale" | "invalid" | "unsupported" | string;
  normalized_value: number | null;
  directional_value: number | null;
  interconnected_value?: number | null;
  interconnected_directional_value?: number | null;
  quality: number;
  learned_influence: number;
  source: string;
  event_time_ms?: number;
  available_at_ms?: number;
};
type HierarchyMainstreamView = {
  key: string;
  normalized_value: number | null;
  directional_value: number | null;
  base_normalized_value?: number | null;
  base_directional_value?: number | null;
  coverage: number;
  feeder_keys: string[];
};
type HierarchyRelationshipView = {
  source_key: string;
  target_key: string;
  source_provenance: string;
  target_provenance: string;
  normalization_fingerprint: string;
  training: { count: number };
  validation_samples: number;
  validation_baseline_sse: number;
  validation_model_sse: number;
  signed_influence: number;
  weight: number;
  confidence: number;
  status: "candidate" | "active" | "rejected" | string;
};
type HierarchySnapshotView = {
  event_time_ms?: number;
  feeders: HierarchyFeederView[];
  mainstreams?: HierarchyMainstreamView[];
  normalized_market_vector?: Array<number | null>;
  market_normalized_value?: number | null;
  market_directional_value?: number | null;
  layer_keys: string[];
  all_layer_relationships: number[][];
  feeder_relationship_states?: HierarchyRelationshipView[];
  mainstream_relationship_states?: HierarchyRelationshipView[];
};
type AdaptiveReplayDecision = QoinVectorDecision & {
  hierarchy?: { normalized_snapshot?: HierarchySnapshotView } | null;
  feature_names?: string[];
  feature_values?: Array<number | null>;
  attention?: number[][];
  learned_relationships?: number[][];
  attended_features?: number[];
  directional_contributions?: number[];
  action?: string;
};

function isAdaptiveReplayDecision(decision: QoinVectorDecision | null): decision is AdaptiveReplayDecision {
  const trace = decision as AdaptiveReplayDecision | null;
  if (!trace) return false;
  const names = trace.feature_names;
  const attention = trace.attention;
  const learned = trace.learned_relationships;
  // An empty discovered schema is meaningful: render zero variables and WAIT,
  // rather than silently substituting the market's candidate-hint template.
  if (!Array.isArray(names) || !Array.isArray(attention) || !Array.isArray(learned)) return false;
  const count = names.length;
  return attention.length === count
    && attention.every(row => row.length === count)
    && learned.length === count
    && learned.every(row => row.length === count);
}

function getHierarchySnapshot(decision: QoinVectorDecision | null): HierarchySnapshotView | undefined {
  if (!decision) return undefined;
  const root = (decision as AdaptiveReplayDecision).hierarchy?.normalized_snapshot;
  if (root && (root.mainstreams?.length || root.feeders?.length)) return root;
  const accountSnapshots = Object.values(decision.account_adaptive_decisions ?? {})
    .map(item => item.hierarchy?.normalized_snapshot as HierarchySnapshotView | undefined)
    .filter((item): item is HierarchySnapshotView => !!item && (item.mainstreams?.length ?? 0) > 0)
    .sort((a, b) => (b.event_time_ms ?? 0) - (a.event_time_ms ?? 0));
  return accountSnapshots[0];
}

function resolveMechanicsMarket(market: string): keyof typeof MARKET_DOMAINS {
  const value = market.toLowerCase().replace(/[^a-z]/g, "");
  if (/(forex|fx|currency|currencies|foreignexchange)/.test(value)) return "forex";
  if (/(stock|stocks|equity|equities|shares)/.test(value)) return "stocks";
  return "derivatives";
}
function featureIndex(decision: QoinVectorDecision | null, key: string, expectedProfile: string): number {
  if (isAdaptiveReplayDecision(decision)) return decision.feature_names?.indexOf(key) ?? -1;
  const profile = decision?.market_mechanics;
  return profile?.profile === expectedProfile && Array.isArray(profile.feature_names) ? profile.feature_names.indexOf(key) : -1;
}
function featureValue(decision: QoinVectorDecision | null, key: string, expectedProfile: string): number | undefined {
  const index = featureIndex(decision, key, expectedProfile);
  const value = index >= 0
    ? isAdaptiveReplayDecision(decision) ? decision.attended_features?.[index] : decision?.market_mechanics?.attended_features?.[index]
    : undefined;
  return typeof value === "number" && Number.isFinite(value) ? value : undefined;
}

const cross = (a: Vec3, b: Vec3): Vec3 => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
const normalize = (v: Vec3): Vec3 => { const n = Math.hypot(...v) || 1; return [v[0] / n, v[1] / n, v[2] / n]; };
const add = (a: Vec3, b: Vec3): Vec3 => [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
const scale3 = (a: Vec3, s: number): Vec3 => [a[0] * s, a[1] * s, a[2] * s];
const midpoint = (a: Vec3, b: Vec3): Vec3 => scale3(add(a, b), 0.5);

function fibonacciSphere(count: number, radius: number, phase = 0): Vec3[] {
  const golden = Math.PI * (3 - Math.sqrt(5));
  return Array.from({ length: count }, (_, i) => {
    const y = 1 - (i / Math.max(1, count - 1)) * 2;
    const ring = Math.sqrt(Math.max(0, 1 - y * y));
    const angle = golden * i + phase;
    return [Math.cos(angle) * ring * radius, y * radius, Math.sin(angle) * ring * radius];
  });
}
function makeScene(mode: "main" | "feeder", domainIndex: number, decision: QoinVectorDecision | null, domains: Domain[], marketProfile: string): { nodes: SceneNode[]; edges: SceneEdge[] } {
  const hierarchy = getHierarchySnapshot(decision);
  const influence = (key: string) => {
    const value = featureValue(decision, key, marketProfile);
    return value == null ? 0 : Math.max(-1, Math.min(1, value));
  };
  if (mode === "main") {
    const positions = fibonacciSphere(domains.length, 2.45, 0.42);
    const nodes = domains.map((domain, i): SceneNode => {
      const mainstream = hierarchy?.mainstreams?.find(item => item.key === domain.key);
      const rawValue = mainstream?.directional_value ?? featureValue(decision, domain.key, marketProfile);
      const value = rawValue == null ? influence(domain.key) : Math.max(-1, Math.min(1, rawValue));
      const base = positions[i];
      return {
        id: domain.name, label: domain.name,
        measure: mainstream?.normalized_value ?? mechanicsMeasure(rawValue),
        sign: rawValue == null ? 0 : Math.sign(rawValue),
        point: [base[0] * (1 + Math.abs(value) * 0.16), base[1] + value * 0.48, base[2] + value * 0.34],
        kind: "main", radius: 14 + Math.abs(value) * 5,
      };
    });
    const profileDecision = decision?.market_mechanics;
    const action = isAdaptiveReplayDecision(decision)
      ? String(decision.action ?? decision.decision ?? "").toUpperCase()
      : String(profileDecision?.profile === marketProfile ? profileDecision.decision : "").toUpperCase();
    const outcome = action === "BUY" || action === "SELL" ? action : "NEUTRAL";
    const marketIndex = nodes.length;
    nodes.push({
      id: "market-vector", label: "MARKET",
      measure: hierarchy?.market_normalized_value ?? null,
      sign: hierarchy?.market_directional_value == null ? 0 : Math.sign(hierarchy.market_directional_value),
      point: [0, 0, 0], kind: "center", radius: 17,
    });
    const forceIndex = nodes.length;
    nodes.push({ id: "force", label: outcome, point: [0, 0.28, 0], kind: "center", radius: 22 });
    const edges: SceneEdge[] = [];

    // Draw only outcome-validated directed mainstream links. Descriptive
    // same-bar correlations are not substitutes for learned influence weights.
    const mainstreamLinks = hierarchy?.mainstream_relationship_states ?? [];
    const mainstreamLinkByKey = new Map<string, HierarchyRelationshipView>(mainstreamLinks.map(link => [link.source_key + "->" + link.target_key, link] as const));
    for (let from = 0; from < domains.length; from++) {
      for (let to = from + 1; to < domains.length; to++) {
        const forward = mainstreamLinkByKey.get(domains[from].key + "->" + domains[to].key);
        const reverse = mainstreamLinkByKey.get(domains[to].key + "->" + domains[from].key);
        const strength = Math.max(
          forward?.status === "active" ? forward.weight * forward.confidence : 0,
          reverse?.status === "active" ? reverse.weight * reverse.confidence : 0,
        );
        edges.push({ from, to, strength });
      }
    }

    // Every mainstream contributes to the normalized market aggregate, which
    // then feeds the final BUY / SELL / NEUTRAL decision node.
    for (let index = 0; index < domains.length; index++) {
      const mainstream = hierarchy?.mainstreams?.find(item => item.key === domains[index].key);
      edges.push({ from: index, to: marketIndex,
        strength: mainstream?.coverage ?? Math.abs(influence(domains[index].key)) });
    }
    edges.push({ from: marketIndex, to: forceIndex,
      strength: Math.abs(hierarchy?.market_directional_value ?? 0), terminal: true });
    return { nodes, edges };
  }
  const domain = domains[domainIndex];
  // The detailed feeder field is intentionally limited to Funding Pressure.
  // Keep the six defined feeder slots and ignore unrelated feeder families.
  const observedFeeders = domain.key === "funding_pressure"
    ? (hierarchy?.feeders.filter(feeder => feeder.mainstream_key === "funding_pressure") ?? []).slice(0, 6)
    : [];
  const positions = fibonacciSphere(observedFeeders.length, 2.18, 0.7);
  const nodes: SceneNode[] = [
    { id: domain.name, label: domain.name, point: [0, 0, 0], kind: "center", radius: 19 },
    ...observedFeeders.map((feeder, i): SceneNode => {
      const normalized = feeder.interconnected_value ?? feeder.normalized_value;
      const direction = feeder.interconnected_directional_value ?? feeder.directional_value ?? 0;
      return {
        id: feeder.key,
        label: feeder.key.replaceAll("_", " ").replace(/\b\w/g, letter => letter.toUpperCase()),
        measure: normalized,
        sign: Math.sign(direction),
        point: positions[i],
        kind: "feeder",
        radius: 8 + Math.max(0, Math.min(1, feeder.quality)) * 5,
      };
    }),
  ];
  const feederLinks = hierarchy?.feeder_relationship_states ?? [];
  const feederLinkByKey = new Map<string, HierarchyRelationshipView>(feederLinks.map(link => [link.source_key + "->" + link.target_key, link] as const));
  const edges: SceneEdge[] = [];
  observedFeeders.forEach((feeder, i) => {
    edges.push({ from: i + 1, to: 0,
      strength: Math.max(0, Math.min(1, feeder.learned_influence * feeder.quality)) });
    for (let j = i + 1; j < observedFeeders.length; j++) {
      const other = observedFeeders[j];
      const forward = feederLinkByKey.get(feeder.key + "->" + other.key);
      const reverse = feederLinkByKey.get(other.key + "->" + feeder.key);
      const strength = Math.max(
        forward?.status === "active" ? forward.weight * forward.confidence : 0,
        reverse?.status === "active" ? reverse.weight * reverse.confidence : 0,
      );
      edges.push({ from: i + 1, to: j + 1, strength });
    }
  });
  return { nodes, edges };
}

type Mat4 = Float32Array;
function perspective4(fov: number, aspect: number, near: number, far: number): Mat4 {
  const f = 1 / Math.tan(fov / 2), nf = 1 / (near - far), out = new Float32Array(16);
  out[0] = f / aspect; out[5] = f; out[10] = (far + near) * nf; out[11] = -1;
  out[14] = 2 * far * near * nf;
  return out;
}
function lookAt4(eye: Vec3, target: Vec3 = [0, 0, 0]): Mat4 {
  const z = normalize([eye[0] - target[0], eye[1] - target[1], eye[2] - target[2]]);
  const x = normalize(cross([0, 1, 0], z)), y = cross(z, x), out = new Float32Array(16);
  out[0] = x[0]; out[1] = y[0]; out[2] = z[0]; out[3] = 0;
  out[4] = x[1]; out[5] = y[1]; out[6] = z[1]; out[7] = 0;
  out[8] = x[2]; out[9] = y[2]; out[10] = z[2]; out[11] = 0;
  out[12] = -(x[0] * eye[0] + x[1] * eye[1] + x[2] * eye[2]);
  out[13] = -(y[0] * eye[0] + y[1] * eye[1] + y[2] * eye[2]);
  out[14] = -(z[0] * eye[0] + z[1] * eye[1] + z[2] * eye[2]); out[15] = 1;
  return out;
}
function multiply4(a: Mat4, b: Mat4): Mat4 {
  const out = new Float32Array(16);
  for (let column = 0; column < 4; column++) for (let row = 0; row < 4; row++) {
    out[column * 4 + row] = a[row] * b[column * 4] + a[4 + row] * b[column * 4 + 1] +
      a[8 + row] * b[column * 4 + 2] + a[12 + row] * b[column * 4 + 3];
  }
  return out;
}
function model4(point: Vec3, radius: number): Mat4 {
  return new Float32Array([radius, 0, 0, 0, 0, radius, 0, 0, 0, 0, radius, 0, point[0], point[1], point[2], 1]);
}
function project3(point: Vec3, viewProjection: Mat4, width: number, height: number) {
  const x = viewProjection[0] * point[0] + viewProjection[4] * point[1] + viewProjection[8] * point[2] + viewProjection[12];
  const y = viewProjection[1] * point[0] + viewProjection[5] * point[1] + viewProjection[9] * point[2] + viewProjection[13];
  const z = viewProjection[2] * point[0] + viewProjection[6] * point[1] + viewProjection[10] * point[2] + viewProjection[14];
  const w = viewProjection[3] * point[0] + viewProjection[7] * point[1] + viewProjection[11] * point[2] + viewProjection[15];
  if (w <= 0.0001) return { x: -10000, y: -10000, z: 1 };
  return { x: (x / w * 0.5 + 0.5) * width, y: (0.5 - y / w * 0.5) * height, z: z / w };
}
function createSphereMesh(latitudeBands = 14, longitudeBands = 20) {
  const vertices: number[] = [], indices: number[] = [];
  for (let latitude = 0; latitude <= latitudeBands; latitude++) {
    const theta = latitude * Math.PI / latitudeBands, sinTheta = Math.sin(theta), cosTheta = Math.cos(theta);
    for (let longitude = 0; longitude <= longitudeBands; longitude++) {
      const phi = longitude * 2 * Math.PI / longitudeBands;
      const x = Math.cos(phi) * sinTheta, y = cosTheta, z = Math.sin(phi) * sinTheta;
      vertices.push(x, y, z, x, y, z);
    }
  }
  for (let latitude = 0; latitude < latitudeBands; latitude++) for (let longitude = 0; longitude < longitudeBands; longitude++) {
    const first = latitude * (longitudeBands + 1) + longitude, second = first + longitudeBands + 1;
    indices.push(first, second, first + 1, second, second + 1, first + 1);
  }
  return { vertices: new Float32Array(vertices), indices: new Uint16Array(indices) };
}

function FieldCanvas({ mode, domainIndex, onSelect, decision, replayPositions, domains, marketProfile }: {
  mode: "main" | "feeder";
  marketProfile: string;
  domainIndex: number;
  onSelect?: (index: number) => void;
  decision: QoinVectorDecision | null;
  replayPositions?: QoinReplayFrame["mechanics_3d"];
  domains: Domain[];
}) {
  const hostRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const labelRefs = useRef<(HTMLSpanElement | null)[]>([]);
  const selectRef = useRef(onSelect);
  selectRef.current = onSelect;
  const scene = useMemo(() => makeScene(mode, domainIndex, decision, domains, marketProfile), [mode, domainIndex, decision, domains, marketProfile]);
  const replayPointMap = useMemo(() => replayPositions?.length
    ? Object.fromEntries(replayPositions.map(point => [point.id, [point.x, point.y, point.z] as Vec3]))
    : null, [replayPositions]);
  const activePoints = replayPointMap;
  const renderScene = useMemo(() => activePoints ? ({
    nodes: scene.nodes.map((node, index) => ({ ...node, point: activePoints[index + 1] ?? node.point })),
    edges: scene.edges,
  }) : scene, [scene, activePoints]);
  const renderSceneRef = useRef(renderScene);
  renderSceneRef.current = renderScene;
  const drawRef = useRef<(() => void) | null>(null);

  useEffect(() => {
    const host = hostRef.current;
    const canvas = canvasRef.current;
    if (!host || !canvas) return;
    host.dataset.rendererStatus = "loading";
    const gl = canvas.getContext("webgl", { alpha: true, antialias: true, powerPreference: "high-performance" });
    if (!gl) { host.dataset.rendererStatus = "unavailable"; return; }

    const sphereVertexSource = `
      attribute vec3 aPosition; attribute vec3 aNormal;
      uniform mat4 uModel; uniform mat4 uViewProjection; varying vec3 vNormal;
      void main() {
        vec4 world = uModel * vec4(aPosition, 1.0);
        gl_Position = uViewProjection * world;
        vNormal = normalize((uModel * vec4(aNormal, 0.0)).xyz);
      }
    `;
    const sphereFragmentSource = `
      precision mediump float; uniform vec4 uColor; uniform vec3 uLightDirection; varying vec3 vNormal;
      void main() {
        vec3 normal = normalize(vNormal);
        float diffuse = max(dot(normal, normalize(-uLightDirection)), 0.0);
        float rim = pow(1.0 - max(dot(normal, vec3(0.0, 0.0, 1.0)), 0.0), 2.0);
        vec3 lit = uColor.rgb * (0.40 + 0.60 * diffuse) + vec3(0.18, 0.38, 0.62) * rim * 0.24;
        gl_FragColor = vec4(lit, uColor.a);
      }
    `;
    const lineVertexSource = `
      attribute vec3 aPosition; attribute vec4 aColor; uniform mat4 uViewProjection; varying vec4 vColor;
      void main() { gl_Position = uViewProjection * vec4(aPosition, 1.0); vColor = aColor; }
    `;
    const lineFragmentSource = `
      precision mediump float; varying vec4 vColor;
      void main() { gl_FragColor = vColor; }
    `;
    const compile = (kind: number, source: string) => {
      const shader = gl.createShader(kind);
      if (!shader) throw new Error("WebGL shader allocation failed");
      gl.shaderSource(shader, source); gl.compileShader(shader);
      if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) {
        const message = gl.getShaderInfoLog(shader) || "WebGL shader compilation failed";
        gl.deleteShader(shader); throw new Error(message);
      }
      return shader;
    };
    const link = (vertexSource: string, fragmentSource: string) => {
      const vertex = compile(gl.VERTEX_SHADER, vertexSource), fragment = compile(gl.FRAGMENT_SHADER, fragmentSource);
      const program = gl.createProgram();
      if (!program) throw new Error("WebGL program allocation failed");
      gl.attachShader(program, vertex); gl.attachShader(program, fragment); gl.linkProgram(program);
      gl.deleteShader(vertex); gl.deleteShader(fragment);
      if (!gl.getProgramParameter(program, gl.LINK_STATUS)) {
        const message = gl.getProgramInfoLog(program) || "WebGL program link failed";
        gl.deleteProgram(program); throw new Error(message);
      }
      return program;
    };
    let sphereProgram: WebGLProgram, lineProgram: WebGLProgram;
    try { sphereProgram = link(sphereVertexSource, sphereFragmentSource); lineProgram = link(lineVertexSource, lineFragmentSource); }
    catch { host.dataset.rendererStatus = "unavailable"; return; }

    const sphereMesh = createSphereMesh(), sphereVertexBuffer = gl.createBuffer(), sphereIndexBuffer = gl.createBuffer(), lineBuffer = gl.createBuffer();
    if (!sphereVertexBuffer || !sphereIndexBuffer || !lineBuffer) {
      host.dataset.rendererStatus = "unavailable";
      gl.deleteProgram(sphereProgram); gl.deleteProgram(lineProgram); return;
    }
    host.dataset.rendererStatus = "ready";
    gl.bindBuffer(gl.ARRAY_BUFFER, sphereVertexBuffer); gl.bufferData(gl.ARRAY_BUFFER, sphereMesh.vertices, gl.STATIC_DRAW);
    gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, sphereIndexBuffer); gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, sphereMesh.indices, gl.STATIC_DRAW);
    const spherePosition = gl.getAttribLocation(sphereProgram, "aPosition"), sphereNormal = gl.getAttribLocation(sphereProgram, "aNormal");
    const sphereModel = gl.getUniformLocation(sphereProgram, "uModel"), sphereViewProjection = gl.getUniformLocation(sphereProgram, "uViewProjection");
    const sphereColor = gl.getUniformLocation(sphereProgram, "uColor"), sphereLight = gl.getUniformLocation(sphereProgram, "uLightDirection");
    const linePosition = gl.getAttribLocation(lineProgram, "aPosition"), lineColor = gl.getAttribLocation(lineProgram, "aColor");
    const lineViewProjection = gl.getUniformLocation(lineProgram, "uViewProjection");
    gl.enable(gl.BLEND); gl.blendFunc(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA);
    gl.enable(gl.DEPTH_TEST); gl.depthFunc(gl.LEQUAL); gl.disable(gl.CULL_FACE); gl.clearDepth(1);
    let width = 0, height = 0, dpr = 1, yaw = -0.48, pitch = 0.28, zoom = 1, raf = 0;
    let viewProjection = perspective4(Math.PI / 4.1, 1, 0.08, 60);
    let drag: { x: number; y: number; lastX: number; lastY: number; moved: boolean } | null = null;

    const updateCamera = () => {
      const portraitFit = Math.max(1, height / Math.max(1, width) * 0.88);
      const distance = 7.2 * portraitFit / zoom;
      const eye: Vec3 = [Math.sin(yaw) * Math.cos(pitch) * distance, Math.sin(pitch) * distance, Math.cos(yaw) * Math.cos(pitch) * distance];
      viewProjection = multiply4(perspective4(Math.PI / 4.1, Math.max(0.25, width / Math.max(1, height)), 0.08, 60), lookAt4(eye));
    };
    const controlPoint = (a: Vec3, b: Vec3, index: number): Vec3 => {
      const direction = normalize([b[0] - a[0], b[1] - a[1], b[2] - a[2]]);
      let normal = normalize(cross(direction, [0.23, 1, 0.31]));
      if (!Number.isFinite(normal[0]) || Math.hypot(...normal) < 0.1) normal = normalize(cross(direction, [1, 0, 0]));
      const outward = normalize(midpoint(a, b));
      return add(midpoint(a, b), add(scale3(normal, (mode === "main" ? 0.42 : 0.52) * (index % 2 ? -1 : 1)), scale3(outward, 0.12)));
    };
    const bezier = (a: Vec3, control: Vec3, b: Vec3, t: number): Vec3 => {
      const u = 1 - t; return add(add(scale3(a, u * u), scale3(control, 2 * u * t)), scale3(b, t * t));
    };
    const appendLine = (target: number[], point: Vec3, rgba: [number, number, number, number]) => {
      target.push(point[0], point[1], point[2], rgba[0], rgba[1], rgba[2], rgba[3]);
    };
    const drawLines = (vertices: number[]) => {
      if (!vertices.length) return;
      gl.useProgram(lineProgram); gl.bindBuffer(gl.ARRAY_BUFFER, lineBuffer);
      gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(vertices), gl.DYNAMIC_DRAW);
      const stride = 7 * Float32Array.BYTES_PER_ELEMENT;
      gl.enableVertexAttribArray(linePosition); gl.vertexAttribPointer(linePosition, 3, gl.FLOAT, false, stride, 0);
      gl.enableVertexAttribArray(lineColor); gl.vertexAttribPointer(lineColor, 4, gl.FLOAT, false, stride, 3 * Float32Array.BYTES_PER_ELEMENT);
      gl.uniformMatrix4fv(lineViewProjection, false, viewProjection); gl.drawArrays(gl.LINES, 0, vertices.length / 7);
    };
    const drawSphere = (point: Vec3, radius: number, rgba: [number, number, number, number]) => {
      gl.useProgram(sphereProgram); gl.bindBuffer(gl.ARRAY_BUFFER, sphereVertexBuffer); gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, sphereIndexBuffer);
      const stride = 6 * Float32Array.BYTES_PER_ELEMENT;
      gl.enableVertexAttribArray(spherePosition); gl.vertexAttribPointer(spherePosition, 3, gl.FLOAT, false, stride, 0);
      gl.enableVertexAttribArray(sphereNormal); gl.vertexAttribPointer(sphereNormal, 3, gl.FLOAT, false, stride, 3 * Float32Array.BYTES_PER_ELEMENT);
      gl.uniformMatrix4fv(sphereModel, false, model4(point, radius)); gl.uniformMatrix4fv(sphereViewProjection, false, viewProjection);
      gl.uniform4fv(sphereColor, rgba); gl.uniform3f(sphereLight, -0.42, 0.72, 0.56);
      gl.drawElements(gl.TRIANGLES, sphereMesh.indices.length, gl.UNSIGNED_SHORT, 0);
    };
    const nodeRadius = (node: SceneNode) => node.kind === "feeder"
      ? 0.105 + Math.max(0, node.radius - 9) * 0.004 : 0.15 + Math.max(0, node.radius - 14) * 0.007;
    const draw = (time = 0) => {
      if (!width || !height) return;
      updateCamera(); gl.viewport(0, 0, canvas.width, canvas.height);
      gl.clearColor(11 / 255, 14 / 255, 17 / 255, 1); gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
      const currentScene = renderSceneRef.current;
      const lines: number[] = [];
      for (let plane = 0; plane < 3; plane++) {
        const guide: Vec3[] = [];
        for (let step = 0; step <= 96; step++) {
          const angle = step / 96 * Math.PI * 2, radius = 2.85;
          guide.push(plane === 0 ? [Math.cos(angle) * radius, Math.sin(angle) * radius * 0.55, 0]
            : plane === 1 ? [Math.cos(angle) * radius * 0.55, 0, Math.sin(angle) * radius]
            : [0, Math.cos(angle) * radius, Math.sin(angle) * radius * 0.55]);
        }
        for (let index = 0; index < guide.length - 1; index++) {
          appendLine(lines, guide[index], [0.22, 0.43, 0.66, 0.12]); appendLine(lines, guide[index + 1], [0.22, 0.43, 0.66, 0.12]);
        }
      }
      currentScene.edges.forEach((edge, index) => {
        const a = currentScene.nodes[edge.from].point, b = currentScene.nodes[edge.to].point, control = controlPoint(a, b, index);
        const strength = edge.strength == null ? 0.34 : Math.max(0, Math.min(1, edge.strength));
        const alpha = edge.terminal ? Math.max(0.12, Math.min(0.82, 0.16 + strength * 0.66)) : Math.max(0.08, Math.min(0.58, 0.16 + strength * 0.38));
        const tint: [number, number, number, number] = [0.941, 0.725, 0.043, edge.terminal ? Math.max(alpha, 0.58) : alpha];
        for (let step = 0; step < 24; step++) {
          appendLine(lines, bezier(a, control, b, step / 24), tint); appendLine(lines, bezier(a, control, b, (step + 1) / 24), tint);
        }
      });
      // Bidirectional flow highlights travel only on real, weighted peer edges.
      // They are line segments (not floating spheres) and encode the live attention exchange.
      if (mode === "main") {
        currentScene.edges.forEach((edge, index) => {
          if (edge.terminal || (edge.strength ?? 0) <= 0.02) return;
          const a = currentScene.nodes[edge.from].point, b = currentScene.nodes[edge.to].point;
          const control = controlPoint(a, b, index);
          const phase = ((time * 0.00018 + index * 0.137) % 1);
          const forwardStart = phase * 0.92, forwardEnd = Math.min(1, forwardStart + 0.075);
          const reverseStart = 1 - forwardStart, reverseEnd = Math.max(0, reverseStart - 0.075);
          const alpha = Math.max(0.34, Math.min(0.88, 0.30 + (edge.strength ?? 0) * 2.2));
          const flow: [number, number, number, number] = [1, 0.82, 0.24, alpha];
          appendLine(lines, bezier(a, control, b, forwardStart), flow);
          appendLine(lines, bezier(a, control, b, forwardEnd), flow);
          appendLine(lines, bezier(a, control, b, reverseStart), flow);
          appendLine(lines, bezier(a, control, b, reverseEnd), flow);
        });
      }
      drawLines(lines);
      currentScene.nodes.forEach(node => {
        const color: [number, number, number, number] = [0.941, 0.725, 0.043, 0.98];
        const radius = nodeRadius(node); drawSphere(node.point, radius, color);
        gl.depthMask(false); drawSphere(node.point, radius * 1.9, [color[0], color[1], color[2], 0.13]); gl.depthMask(true);
      });
      currentScene.nodes.forEach((node, index) => {
        const label = labelRefs.current[index]; if (!label) return;
        const point = project3(node.point, viewProjection, width, height);
        const labelX = Math.max(52, Math.min(width - 52, point.x));
        const labelY = point.y + node.radius + 8;
        label.style.transform = `translate3d(${labelX}px,${labelY}px,0) translate(-50%,-50%)`;
        label.style.opacity = String(Math.max(0.35, Math.min(1, 1.05 - Math.max(0, point.z) * 0.35)));
      });
    };
    drawRef.current = draw;
    const resize = () => {
      const rect = host.getBoundingClientRect(); width = rect.width; height = rect.height; dpr = Math.min(2, window.devicePixelRatio || 1);
      if (!width || !height) return;
      canvas.width = Math.round(width * dpr); canvas.height = Math.round(height * dpr);
      canvas.style.width = `${width}px`; canvas.style.height = `${height}px`; draw(performance.now());
    };
    const hitTest = (x: number, y: number) => {
      let best = -1, distance = 38;
      renderSceneRef.current.nodes.forEach((node, index) => {
        if (node.kind !== "main") return;
        const point = project3(node.point, viewProjection, width, height), candidate = Math.hypot(point.x - x, point.y - y);
        if (candidate < distance) { distance = candidate; best = index; }
      });
      return best;
    };
    const pointerDown = (event: PointerEvent) => {
      drag = { x: event.clientX, y: event.clientY, lastX: event.clientX, lastY: event.clientY, moved: false };
      canvas.setPointerCapture(event.pointerId);
    };
    const pointerMove = (event: PointerEvent) => {
      if (!drag) return;
      const dx = event.clientX - drag.lastX, dy = event.clientY - drag.lastY;
      if (Math.abs(event.clientX - drag.x) + Math.abs(event.clientY - drag.y) > 4) drag.moved = true;
      yaw += dx * 0.008; pitch = Math.max(-1.22, Math.min(1.22, pitch + dy * 0.008));
      drag.lastX = event.clientX; drag.lastY = event.clientY; draw(performance.now());
    };
    const pointerUp = (event: PointerEvent) => {
      if (drag && !drag.moved && mode === "main") {
        const rect = host.getBoundingClientRect(), index = hitTest(event.clientX - rect.left, event.clientY - rect.top);
        if (index >= 0 && renderSceneRef.current.nodes[index]?.kind === "main") selectRef.current?.(index);
      }
      drag = null;
    };
    const wheel = (event: WheelEvent) => {
      event.preventDefault(); zoom = Math.max(0.68, Math.min(1.55, zoom * (event.deltaY > 0 ? 0.94 : 1.06)));
      draw(performance.now());
    };
    canvas.addEventListener("pointerdown", pointerDown); canvas.addEventListener("pointermove", pointerMove);
    canvas.addEventListener("pointerup", pointerUp); canvas.addEventListener("pointercancel", pointerUp);
    canvas.addEventListener("wheel", wheel, { passive: false });
    const observer = new ResizeObserver(resize); observer.observe(host); resize();
    const attentionCount = decision?.attention?.length ?? decision?.market_mechanics?.attention?.length ?? 0;
    if (mode === "main" && domains.length > 0 && attentionCount === domains.length) {
      const animate = (time: number) => { draw(time); raf = window.requestAnimationFrame(animate); };
      raf = window.requestAnimationFrame(animate);
    }
    return () => {
      drawRef.current = null;
      if (raf) window.cancelAnimationFrame(raf);
      observer.disconnect();
      canvas.removeEventListener("pointerdown", pointerDown); canvas.removeEventListener("pointermove", pointerMove);
      canvas.removeEventListener("pointerup", pointerUp); canvas.removeEventListener("pointercancel", pointerUp);
      canvas.removeEventListener("wheel", wheel);
      gl.deleteBuffer(sphereVertexBuffer); gl.deleteBuffer(sphereIndexBuffer); gl.deleteBuffer(lineBuffer);
      gl.deleteProgram(sphereProgram); gl.deleteProgram(lineProgram);
    };
  }, [mode, decision?.attention?.length, decision?.market_mechanics?.attention?.length, domains.length]);
  useEffect(() => {
    drawRef.current?.();
  }, [renderScene]);

  return <div ref={hostRef} className="qoin-vector-field-canvas" role="img" aria-label={mode === "main" ? `${domains.length} adaptive market vectors converging on one force node. Select a vector to inspect its feeders.` : "WebGL three-dimensional feeder field."}>
    <canvas ref={canvasRef} className="qoin-vector-webgl-surface" aria-hidden="true" />
    <div className="qoin-vector-webgl-labels" aria-label="Select a market variable">
      {renderScene.nodes.map((node, index) => <span key={node.id} ref={element => { labelRefs.current[index] = element; }} className={"qoin-vector-webgl-label " + (node.kind === "feeder" ? "feeder" : node.kind === "center" ? "force" : "main")} role={node.kind === "main" && mode === "main" ? "button" : undefined} tabIndex={node.kind === "main" && mode === "main" ? 0 : undefined} aria-label={node.kind === "main" ? "Open feeders for " + node.label : undefined} onClick={node.kind === "main" && mode === "main" ? () => selectRef.current?.(index) : undefined} onKeyDown={node.kind === "main" && mode === "main" ? event => { if (event.key === "Enter" || event.key === " ") { event.preventDefault(); selectRef.current?.(index); } } : undefined} style={{ pointerEvents: node.kind === "main" && mode === "main" ? "auto" : "none", cursor: node.kind === "main" && mode === "main" ? "pointer" : "default" }}><span className="qoin-vector-webgl-name">{node.label.length > 25 ? node.label.slice(0, 23) + "…" : node.label}</span>{node.measure !== undefined ? <span className="qoin-vector-webgl-measure" style={{ "--measure": node.measure ?? 0 } as CSSProperties} title="Measurement, capped between 0 and 1">{node.sign ? (node.sign > 0 ? "▲" : "▼") : ""}{formatMechanicsMeasure(node.measure)}</span> : null}</span>)}
    </div>
    <span className="qoin-vector-webgl-mode">{mode === "main" ? `WEBGL 3D VECTOR FIELD · ${domains.length} DOMAINS` : "WEBGL 3D FEEDER FIELD"}</span>
  </div>;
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

export default function MechanicsScreen({ decision, symbol, instrumentId, market, name, provider, venue, onBack }: Props) {
  const mechanicsMarket = resolveMechanicsMarket(market);
  const baseDomains = MARKET_DOMAINS[mechanicsMarket];
  const [selectedDomain, setSelectedDomain] = useState<number | null>(null);
  const [chartOpen, setChartOpen] = useState(false);
  const visibleDecision = decision;
  const accountDecisions = Object.values(visibleDecision?.account_adaptive_decisions ?? {});
  // Live and replay Mechanics both render the backend's discovered schema.
  // Known definitions provide explanatory feeder labels; unknown discovered
  // variables remain visible instead of being dropped by a market template.
  const hierarchySnapshot = getHierarchySnapshot(visibleDecision);
  const persistedVectorNames = (visibleDecision as (QoinVectorDecision & {
    vector_state?: { variables?: Array<{ name?: string }> } | null;
  }) | null)?.vector_state?.variables
    ?.map(item => item.name)
    .filter((name): name is string => typeof name === "string" && name.length > 0) ?? [];
  const discoveredNames = persistedVectorNames.length
    ? persistedVectorNames
    : isAdaptiveReplayDecision(visibleDecision)
      ? visibleDecision.feature_names ?? []
      : visibleDecision?.market_mechanics?.profile === mechanicsMarket
        ? visibleDecision.market_mechanics.feature_names
        : hierarchySnapshot?.mainstreams?.map(item => item.key)
          ?? visibleDecision?.feature_names
          ?? visibleDecision?.feature_trace?.map(item => item.name)
          ?? [];
  const hierarchyFeeders = hierarchySnapshot?.feeders ?? [];
  const visibleDomains = discoveredNames.map(key => {
        const known = baseDomains.find(domain => domain.key === key);
        const observed = hierarchyFeeders.filter(feeder => feeder.mainstream_key === key);
        return {
          key,
          name: known?.name ?? key.replaceAll("_", " ").replace(/\b\w/g, letter => letter.toUpperCase()),
          short: known?.short ?? key.replaceAll("_", " "),
          // Funding Pressure is the only supported feeder-geometry domain.
          // Other mainstream variables remain in the market field and metrics,
          // but are not exposed as feeder modals.
          feeders: key === "funding_pressure"
            ? observed.map(feeder => feeder.key).slice(0, 6)
            : [],
        };
      });
  const domains = visibleDomains;
  const [accountExecutionAttempts, setAccountExecutionAttempts] = useState<Record<string, QoinDecisionExecutionAttempt[]>>({});
  const accountDecisionIds = accountDecisions.map(item => item.decision_record_id).filter((id): id is string => !!id);
  const accountDecisionIdsKey = accountDecisionIds.join("|");
  const [temporalHistory, setTemporalHistory] = useState<QoinAdaptiveTemporalEvent[]>([]);
  const [edgeHistory, setEdgeHistory] = useState<QoinEdgeLifecycleObservation[]>([]);
  const [temporalCalibration, setTemporalCalibration] = useState<QoinTemporalCalibration | null>(null);
  useEffect(() => {
    let active = true;
    const ids = accountDecisionIdsKey ? accountDecisionIdsKey.split("|") : [];
    if (!ids.length) {
      setAccountExecutionAttempts({});
      return () => { active = false; };
    }
    const load = () => {
      Promise.all(ids.map(async id => {
        try {
          const response = await getQoinDecisionExecutionAttempts(id);
          return [id, response.items ?? []] as const;
        } catch {
          return [id, []] as const;
        }
      })).then(items => {
        if (active) setAccountExecutionAttempts(Object.fromEntries(items));
      });
    };
    load();
    const timer = window.setInterval(load, 5000);
    return () => { active = false; window.clearInterval(timer); };
  }, [accountDecisionIdsKey]);
  const temporalEstimate = visibleDecision?.temporal
    ?? visibleDecision?.market_mechanics?.temporal
    ?? (visibleDecision?.vector_trace?.temporal as NonNullable<QoinVectorDecision["temporal"]> | undefined)
    ?? temporalHistory[0]?.temporal;
  const edgeLifecycle = visibleDecision?.edge_lifecycle
    ?? visibleDecision?.market_mechanics?.edge_lifecycle
    ?? (visibleDecision?.vector_trace?.edge_lifecycle as NonNullable<QoinVectorDecision["edge_lifecycle"]> | undefined)
    ?? temporalHistory[0]?.edge_lifecycle;
  useEffect(() => {
    let active = true;
    const resolvedInstrumentId = instrumentId || decision?.market_mechanics?.instrument_id;
    const resolvedVenueId = decision?.venue;
    if (!resolvedInstrumentId || !resolvedVenueId) {
      setTemporalHistory([]);
      return () => { active = false; };
    }
    const loadTemporalHistory = () => {
      getQoinAdaptiveTemporalHistory(resolvedInstrumentId, resolvedVenueId, 30)
        .then(response => { if (active) { setTemporalHistory(response.items ?? []); setEdgeHistory(response.edge_observations ?? []); setTemporalCalibration(response.temporal_calibration ?? null); } })
        .catch(() => { if (active) { setTemporalHistory([]); setEdgeHistory([]); setTemporalCalibration(null); } });
    };
    loadTemporalHistory();
    const timer = window.setInterval(loadTemporalHistory, 15000);
    return () => { active = false; window.clearInterval(timer); };
  }, [decision?.market_mechanics?.instrument_id, decision?.venue, instrumentId]);
  const result = terminalOutcome(visibleDecision, mechanicsMarket);
  const hierarchy = hierarchySnapshot;
  const observedMainstreams = hierarchy?.mainstreams ?? [];
  const observedFeeders = hierarchy?.feeders ?? [];
  const activeFeederLinks = (hierarchy?.feeder_relationship_states ?? []).filter(link => link.status === "active");
  const activeMainstreamLinks = (hierarchy?.mainstream_relationship_states ?? []).filter(link => link.status === "active");
  const measuredVariables = domains.map(domain => {
    const mainstream = observedMainstreams.find(item => item.key === domain.key);
    const index = featureIndex(visibleDecision, domain.key, mechanicsMarket);
    const fallback = index >= 0
      ? (isAdaptiveReplayDecision(visibleDecision) ? visibleDecision.attended_features?.[index] : visibleDecision?.market_mechanics?.attended_features?.[index])
      : undefined;
    return {
      ...domain,
      normalized: mainstream?.normalized_value ?? null,
      directional: mainstream?.directional_value ?? (typeof fallback === "number" && Number.isFinite(fallback) ? fallback : null),
      coverage: mainstream?.coverage ?? null,
      feederCount: observedFeeders.filter(feeder => feeder.mainstream_key === domain.key).length,
    };
  });
  const activeDomainIndex = selectedDomain == null ? null : Math.min(selectedDomain, Math.max(0, visibleDomains.length - 1));
  const activeDomain = activeDomainIndex == null ? null : visibleDomains[activeDomainIndex];
  useEffect(() => {
    if (!chartOpen && activeDomain == null) return;
    const previousOverflow = document.body.style.overflow;
    const previousOverscroll = document.body.style.overscrollBehavior;
    document.body.style.overflow = "hidden";
    document.body.style.overscrollBehavior = "none";
    return () => {
      document.body.style.overflow = previousOverflow;
      document.body.style.overscrollBehavior = previousOverscroll;
    };
  }, [chartOpen, activeDomain]);
  useEffect(() => {
    if (selectedDomain == null && !chartOpen) return;
    const close = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      if (chartOpen) setChartOpen(false);
      else setSelectedDomain(null);
    };
    window.addEventListener("keydown", close);
    return () => window.removeEventListener("keydown", close);
  }, [selectedDomain, chartOpen]);
  return <main className="qoin-mechanics-screen qoin-vector-field-screen" aria-label="Instrument vector mechanics">
    <header className="qoin-vector-field-header">
      <button type="button" className="qoin-vector-back" onClick={onBack} aria-label="Back to instruments">←</button>
      {providerLogoUrl(provider, venue) ? <img className="qoin-provider-avatar" src={providerLogoUrl(provider, venue)} alt={provider || venue || "Exchange"} title={provider || venue} loading="lazy" /> : <span className="qoin-provider-avatar qoin-provider-avatar-fallback" aria-hidden="true">{(provider || venue || name).slice(0, 1).toUpperCase()}</span>}
      <div className="qoin-vector-title"><strong>{name}</strong><span>LIVE MECHANICS · {mechanicsMarket} · {visibleDomains.length} market variables</span></div>
      {result ? <span className={"qoin-vector-header-outcome " + result.toLowerCase()}>{result.toLowerCase()}</span> : null}
      <button type="button" className="qoin-vector-chart-trigger" onClick={() => setChartOpen(true)} aria-label="Open market chart">
        <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M3 19.5h18M5 16l4-4 3 2 7-7M15 7h4v4" /></svg>
      </button>
    </header>

    {accountDecisions.length ? <section className="qoin-adaptive-temporal" aria-label="Account-specific Mechanics decisions">
      <header><strong>Account-specific decisions</strong><span>Independent learned state</span></header>
      <div className="qoin-adaptive-temporal-scales">
        {accountDecisions.map((item, index) => <div key={item.broker_id + ":" + item.account_id + ":" + item.instrument_id + ":" + index}>
          <strong>{item.broker_id ?? "Broker"} · {item.account_id ?? "Account"}</strong>
          <span>{String(item.action ?? "WAIT").toUpperCase()} · score {item.score == null ? "—" : item.score.toFixed(4)} · edge {item.edge_lifecycle?.lifecycle_status ?? "unavailable"} · {item.edge_execution_eligible ? "account edge eligible" : "account edge not eligible"}</span>
          <span>{item.decision_record_id && (accountExecutionAttempts[item.decision_record_id]?.length ?? 0) ? formatDecisionExecutionOutcome(accountExecutionAttempts[item.decision_record_id]) : "No account execution attempt recorded."}</span>
        </div>)}
      </div>
    </section> : null}

    {temporalEstimate ? <section className="qoin-adaptive-temporal" aria-label="Adaptive temporal intelligence">
      <header><strong>Adaptive temporal intelligence</strong><span>{edgeLifecycle?.lifecycle_status.replaceAll("_", " ") ?? temporalEstimate.lifecycle_status.replaceAll("_", " ")} · {edgeLifecycle?.dominant_scale ?? temporalEstimate.dominant_scale} scale</span></header>
      {edgeLifecycle ? <div className="qoin-adaptive-temporal-confidence">
        <span>Edge {edgeLifecycle.edge_id.slice(0, 12)} · generation {edgeLifecycle.generation}</span>
        <span>Direction {edgeLifecycle.direction.toUpperCase()}</span>
        <span>Strength {(edgeLifecycle.strength * 100).toFixed(1)}% · peak {(edgeLifecycle.maximum_strength * 100).toFixed(1)}%</span>
        <span>Maturity {(edgeLifecycle.maturity * 100).toFixed(1)}% · decay {(edgeLifecycle.decay_progression * 100).toFixed(1)}%</span>
        <span>Remaining estimate {edgeLifecycle.estimated_remaining_validity_windows} windows</span>
        <span>Scale disagreement {edgeLifecycle.conflicting_scales ? "detected" : "not detected"}</span>
        <span>Data {edgeLifecycle.data_availability_status.replaceAll("_", " ").toLowerCase()} · missed windows {edgeLifecycle.missed_observation_windows}</span>
        <span>{edgeLifecycle.decision_eligible_at_ms ? "Decision eligible recorded" : edgeLifecycle.expired_at_ms ? "Edge expired" : edgeLifecycle.invalidated_at_ms ? "Edge invalidated" : "Eligibility not yet recorded"}</span>
      </div> : <small>Persistent edge identity is not available for this decision.</small>}
      <div className="qoin-adaptive-temporal-horizons">
        <div><span>Learning horizon</span><strong>{temporalEstimate.learning_horizon_windows} windows</strong></div>
        <div><span>Observation horizon</span><strong>{temporalEstimate.observation_horizon_windows} windows</strong></div>
        <div><span>Decision horizon</span><strong>{temporalEstimate.decision_horizon_windows} windows</strong></div>
        <div><span>Edge validity</span><strong>{temporalEstimate.edge_validity_horizon_windows ? temporalEstimate.edge_validity_horizon_windows + " windows" : "No active edge"}</strong></div>
      </div>
      <div className="qoin-adaptive-temporal-confidence">
        <span>Confidence {(temporalEstimate.temporal_confidence * 100).toFixed(1)}%</span>
        <span>Uncertainty {(temporalEstimate.temporal_uncertainty * 100).toFixed(1)}%</span>
        <span>Relationship stability {(temporalEstimate.relationship_stability * 100).toFixed(1)}%</span>
        <span>Opportunity maturity {(temporalEstimate.opportunity_maturity * 100).toFixed(1)}%</span>
      </div>
      <div className="qoin-adaptive-temporal-scales">
        {edgeLifecycle?.scales?.length ? edgeLifecycle.scales.map(scale => <div key={scale.name}>
          <strong>{scale.name}</strong><span>Observations {scale.observations} · Strength {(scale.strength_mean * 100).toFixed(1)}% · Stability {(scale.relationship_stability * 100).toFixed(1)}% · Confidence {(scale.confidence * 100).toFixed(1)}% · Uncertainty {(scale.uncertainty * 100).toFixed(1)}% · timely outcomes {scale.successful_outcomes}/{scale.completed_outcomes}</span>
        </div>) : temporalEstimate.scales.map(scale => <div key={scale.name}>
          <strong>{scale.name}</strong><span>Learn {scale.learning_horizon_windows} · Observe {scale.observation_horizon_windows} · Decide {scale.decision_horizon_windows} · Valid {scale.edge_validity_horizon_windows}</span>
        </div>)}
      </div>
      {temporalCalibration ? <div className="qoin-adaptive-temporal-confidence">
        <span>Calibration {temporalCalibration.version}</span>
        <span>Completed edges {temporalCalibration.completed_edges}</span>
        <span>Observed maturity {temporalCalibration.mean_maturity_windows.toFixed(2)} windows · {temporalCalibration.maturity_timing_observations ?? 0} matured edges</span>
        <span>Observed time to peak {temporalCalibration.peak_timing_observations ? temporalCalibration.mean_time_to_peak_windows.toFixed(2) + " windows" : "awaiting peak observations"}</span>
        <span>Observed lifetime {temporalCalibration.mean_lifetime_windows.toFixed(2)} windows</span>
        <span>Mean peak strength {(temporalCalibration.mean_peak_strength * 100).toFixed(1)}%</span>
        <span>Timely decisions {temporalCalibration.timely_decisions}</span>
        <span>Late decisions {temporalCalibration.late_decisions}</span>
        <span>Unpromoted expired edges {temporalCalibration.unpromoted_expired_edges}</span>
        <span>Last outcome available {temporalCalibration.last_outcome_available_at_ms ? new Date(temporalCalibration.last_outcome_available_at_ms).toLocaleString() : "—"}</span>
      </div> : <small>Temporal calibration is waiting for completed edge outcomes.</small>}
      {edgeHistory.length ? <div className="qoin-adaptive-temporal-scales" aria-label="Historical edge lifecycle">
        {edgeHistory.slice(0, 8).map((item, index) => <div key={item.edge_id + "-" + item.event_time_ms + "-" + index}>
          <strong>Generation {item.generation ?? "—"} · {item.lifecycle_status ?? "Unavailable"}</strong>
          <span>{item.direction ?? "—"} · strength {item.strength == null ? "—" : (item.strength * 100).toFixed(1) + "%"} · maturity {item.maturity == null ? "—" : (item.maturity * 100).toFixed(1) + "%"} · decay {item.decay_progression == null ? "—" : (item.decay_progression * 100).toFixed(1) + "%"}</span>
        </div>)}
      </div> : <small>No persisted edge observations are available yet.</small>}
      <small>{temporalEstimate.decision_eligible ? "Temporal evidence is mature enough for decision evaluation; existing signal and risk gates still apply." : "Temporal evidence is still developing. No signal or execution permission is granted by this estimate."}</small>
    </section> : null}

    <section className="qoin-vector-field-stage">
      {visibleDomains.length > 0
        ? <FieldCanvas mode="main" domainIndex={0} onSelect={index => {
            if (visibleDomains[index]?.key === "funding_pressure") setSelectedDomain(index);
          }} decision={visibleDecision} domains={visibleDomains} marketProfile={mechanicsMarket} />
        : <FieldCanvas mode="main" domainIndex={0} onSelect={() => undefined} decision={visibleDecision} domains={[]} marketProfile={mechanicsMarket} />}
    </section>

    <section className="qoin-mechanics-report-preview" aria-label="Engine variables and metrics">
      <header className="qoin-mechanics-report-heading">
        <div><strong>Engine variables &amp; metrics</strong><span>{symbol} · observed mainstream measurements and feeder coverage</span></div>
        <span>{measuredVariables.length} variables</span>
      </header>
      <div className="qoin-mechanics-report-metrics" aria-label="Engine metrics">
        <div><span>Market vector</span><strong>{hierarchy?.market_normalized_value == null ? "—" : formatMechanicsMeasure(hierarchy.market_normalized_value)}</strong></div>
        <div><span>Observed feeders</span><strong>{observedFeeders.length}</strong></div>
        <div><span>Active feeder links</span><strong>{activeFeederLinks.length}</strong></div>
        <div><span>Active variable links</span><strong>{activeMainstreamLinks.length}</strong></div>
        <div><span>Market direction</span><strong>{hierarchy?.market_directional_value == null ? "—" : hierarchy.market_directional_value.toFixed(4)}</strong></div>
      </div>
      <div className="qoin-engine-variable-grid">
        {measuredVariables.map(variable => <article className="qoin-engine-variable" key={variable.key}>
          <div><strong>{variable.name}</strong><span>{variable.feederCount} feeders</span></div>
          <div className="qoin-engine-variable-meter" role="img" aria-label={variable.name + " normalized value " + (variable.normalized == null ? "unavailable" : variable.normalized.toFixed(4))}>
            <span style={{ width: variable.normalized == null ? "0%" : Math.max(0, Math.min(1, variable.normalized)) * 100 + "%" }} />
          </div>
          <dl>
            <div><dt>Normalized</dt><dd>{variable.normalized == null ? "—" : variable.normalized.toFixed(4)}</dd></div>
            <div><dt>Directional</dt><dd>{variable.directional == null ? "—" : variable.directional.toFixed(4)}</dd></div>
            <div><dt>Coverage</dt><dd>{variable.coverage == null ? "—" : (variable.coverage * 100).toFixed(1) + "%"}</dd></div>
          </dl>
        </article>)}
      </div>
      {!measuredVariables.some(variable => variable.normalized != null || variable.directional != null)
        ? <p className="qoin-engine-variables-empty">{measuredVariables.length
            ? "The backend schema is discovered, but this provider window has no valid measured mainstream values yet. Values remain unavailable; none are synthesized."
            : "Waiting for provider-backed Mechanics schema and observations. No sample variables or readings are substituted."}</p>
        : null}
    </section>

    {chartOpen ? createPortal(<div className="qoin-chart-sheet-backdrop" data-modal-zone="mechanics" style={getMechanicsModalOwnerStyle() as CSSProperties} role="presentation" onMouseDown={event => { if (event.target === event.currentTarget) setChartOpen(false); }}>
      <section className="qoin-chart-sheet" role="dialog" aria-modal="true" aria-label={name + " price chart"}>
        <header className="qoin-chart-sheet-header"><div><span>MARKET CHART</span><strong>{name}</strong></div><button type="button" onClick={() => setChartOpen(false)} aria-label="Close chart">×</button></header>
        <div className="qoin-chart-sheet-content"><TradingChart symbol={symbol} market={market} name={name} mode="live" /></div>
      </section>
    </div>, document.body) : null}

    {activeDomain ? createPortal(<div className="qoin-vector-modal-backdrop" data-modal-zone="mechanics" style={getMechanicsModalOwnerStyle() as CSSProperties} role="presentation" onMouseDown={(event) => { if (event.target === event.currentTarget) setSelectedDomain(null); }}>
      <section className="qoin-vector-modal" role="dialog" aria-modal="true" aria-label={activeDomain.name + " feeder field"}>
        <header className="qoin-vector-modal-header"><div><span>FEEDER GEOMETRY · SPACING 3</span><h2>{activeDomain.name}</h2><p>{activeDomain.feeders.length ? `Center vector plus ${activeDomain.feeders.length} defined feeders · each feeder connects to the center and other feeders.` : "No feeder definitions are currently published for this discovered variable."}</p></div><button type="button" onClick={() => setSelectedDomain(null)} aria-label="Close feeder modal">×</button></header>
        <FieldCanvas mode="feeder" domainIndex={selectedDomain ?? 0} decision={visibleDecision} domains={domains} marketProfile={mechanicsMarket} />
        <div style={{display:"grid",gap:8,padding:"12px 16px",maxHeight:220,overflowY:"auto"}}>
          {(getHierarchySnapshot(visibleDecision)?.feeders.filter(feeder => feeder.mainstream_key === "funding_pressure").slice(0, 6) ?? []).map(feeder => {
            const hierarchy = getHierarchySnapshot(visibleDecision);
            const age = hierarchy?.event_time_ms != null && feeder.event_time_ms != null ? Math.max(0, hierarchy.event_time_ms - feeder.event_time_ms) : null;
            return <div key={feeder.key} style={{display:"grid",gap:3,padding:"7px 0",borderBottom:"1px solid #2B3139"}}>
              <strong style={{fontSize:11,color:"#EAECEF"}}>{feeder.key.replaceAll("_"," ")} · {feeder.normalized_value == null ? "UNAVAILABLE" : feeder.normalized_value.toFixed(4)}</strong>
              <span style={{fontSize:10,color:"#848E9C"}}>{(feeder.status ?? "missing").toUpperCase()} · Raw normalized {feeder.normalized_value == null ? "—" : feeder.normalized_value.toFixed(4)} · Interconnected {feeder.interconnected_value == null ? "—" : feeder.interconnected_value.toFixed(4)} · Direction {feeder.directional_value == null ? "—" : feeder.directional_value.toFixed(4)} · Feeder weight {feeder.learned_influence.toFixed(4)} · Quality {feeder.quality.toFixed(3)} · Age {age == null ? "—" : Math.round(age/1000)+"s"}</span>
              <span style={{fontSize:10,color:"#848E9C"}}>Source: {feeder.source}</span>
            </div>;
          })}
        </div>
        <div style={{display:"grid",gap:5,padding:"8px 16px",maxHeight:140,overflowY:"auto",borderTop:"1px solid #2B3139"}}>
           <strong style={{fontSize:10,color:"#EAECEF"}}>Validated feeder relationships</strong>
           {(getHierarchySnapshot(visibleDecision)?.feeder_relationship_states?.filter(link => {
             const fundingFeeders = (getHierarchySnapshot(visibleDecision)?.feeders ?? [])
               .filter(feeder => feeder.mainstream_key === "funding_pressure")
               .slice(0, 6)
               .map(feeder => feeder.key);
             return fundingFeeders.includes(link.source_key) && fundingFeeders.includes(link.target_key);
           }) ?? []).map(link => <span key={link.source_key+"->"+link.target_key} style={{fontSize:10,color:"#848E9C"}}>{link.source_key} → {link.target_key} · {link.status.toUpperCase()} · signed {link.signed_influence.toFixed(3)} · weight {link.weight.toFixed(3)} · confidence {link.confidence.toFixed(3)} · train {link.training.count} / validate {link.validation_samples}</span>)}
           <strong style={{fontSize:10,color:"#EAECEF",marginTop:4}}>Mainstream relationships</strong>
           {(getHierarchySnapshot(visibleDecision)?.mainstream_relationship_states?.filter(link => link.source_key === "funding_pressure" || link.target_key === "funding_pressure") ?? []).map(link => <span key={link.source_key+"->"+link.target_key} style={{fontSize:10,color:"#848E9C"}}>{link.source_key} → {link.target_key} · {link.status.toUpperCase()} · signed {link.signed_influence.toFixed(3)} · weight {link.weight.toFixed(3)} · confidence {link.confidence.toFixed(3)} · train {link.training.count} / validate {link.validation_samples}</span>)}
         </div>
         <footer className="qoin-vector-modal-foot"><span><i className="qoin-vector-key center" /> Mainstream center</span><span><i className="qoin-vector-key feeder" /> Feeder variables</span><strong>{Math.min(6, (getHierarchySnapshot(visibleDecision)?.feeders.filter(feeder => feeder.mainstream_key === "funding_pressure").length ?? 0))} actual feeders · {(getHierarchySnapshot(visibleDecision)?.feeder_relationship_states?.filter(link => link.status === "active" && activeDomain.feeders.includes(link.source_key)).length ?? 0)} active outgoing links</strong></footer>
      </section>
    </div>, document.body) : null}

  </main>;
}
