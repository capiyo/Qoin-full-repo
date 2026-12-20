import { useEffect, useMemo, useRef, useState } from "react";
import type { CSSProperties } from "react";
import { createPortal } from "react-dom";
import { formatMechanicsMeasure, mechanicsMeasure, getQoinBacktestSessions, getQoinDecisionExecutionAttempts, formatDecisionExecutionOutcome, formatReplayExecutionOutcome, getQoinAdaptiveTemporalHistory, type QoinAdaptiveTemporalEvent, type QoinTemporalCalibration, type QoinEdgeLifecycleObservation, type QoinDecisionExecutionAttempt, type QoinBacktestSession, type QoinReplayFrame, type QoinStatePacedBacktestResult, type QoinStatePacedExecutionSummary, type QoinVectorDecision, type QoinMarketState } from "@qoin/core";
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
  demo?: boolean;
  demoPrice?: number;
  historicalReplay?: boolean;
  backtesting?: boolean;
  replayFrames?: QoinReplayFrame[];
  onBack: () => void;
  onSwitchMode?: (mode: "live" | "backtest") => void;
  onOpenBacktestMechanics?: (result: QoinStatePacedBacktestResult & { execution?: QoinStatePacedExecutionSummary }) => void;
  showBacktestsPane?: boolean;
};
type Vec3 = [number, number, number];
type Domain = { key: string; name: string; short: string; feeders: string[] };
type SceneNode = { id: string; label: string; point: Vec3; kind: "main" | "center" | "feeder"; radius: number; measure?: number | null; sign?: number };
type SceneEdge = { from: number; to: number; strength?: number; terminal?: boolean };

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

type AdaptiveReplayDecision = QoinVectorDecision & {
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
function featureAttention(decision: QoinVectorDecision | null, fromKey: string, toKey: string, expectedProfile: string): number | undefined {
  const from = featureIndex(decision, fromKey, expectedProfile), to = featureIndex(decision, toKey, expectedProfile);
  const value = from >= 0 && to >= 0
    ? isAdaptiveReplayDecision(decision) ? decision.attention?.[from]?.[to] : decision?.market_mechanics?.attention?.[from]?.[to]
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
  const influence = (key: string) => {
    const value = featureValue(decision, key, marketProfile);
    return value == null ? 0 : Math.max(-1, Math.min(1, value));
  };
  const attention = (fromKey: string, toKey: string) => {
    const value = featureAttention(decision, fromKey, toKey, marketProfile);
    return value == null ? undefined : Math.max(0, Math.min(1, value));
  };
  if (mode === "main") {
    const positions = fibonacciSphere(domains.length, 2.45, 0.42);
    const nodes = domains.map((domain, i): SceneNode => {
      const value = influence(domain.key);
      const rawValue = featureValue(decision, domain.key, marketProfile);
      const base = positions[i];
      return {
        id: domain.name, label: domain.name,
        measure: mechanicsMeasure(rawValue), sign: rawValue == null ? 0 : Math.sign(rawValue),
        point: [base[0] * (1 + Math.abs(value) * 0.16), base[1] + value * 0.48, base[2] + value * 0.34],
        kind: "main", radius: 14 + Math.abs(value) * 5,
      };
    });
    const profileDecision = decision?.market_mechanics;
    const action = isAdaptiveReplayDecision(decision)
      ? String(decision.action ?? decision.decision ?? "").toUpperCase()
      : String(profileDecision?.profile === marketProfile ? profileDecision.decision : "").toUpperCase();
    const outcome = action === "BUY" || action === "SELL" ? action : "NEUTRAL";
    const forceIndex = nodes.length;
    nodes.push({ id: "force", label: outcome, point: [0, 0.18, 0], kind: "center", radius: 22 });
    const edges: SceneEdge[] = [];

    // Fully connect every discovered market variable, regardless of schema size.
    // Use the mean of both directed attention weights where available.
    for (let from = 0; from < domains.length; from++) {
      for (let to = from + 1; to < domains.length; to++) {
        const forward = attention(domains[from].key, domains[to].key);
        const reverse = attention(domains[to].key, domains[from].key);
        const strength = forward != null && reverse != null
          ? (forward + reverse) / 2
          : forward ?? reverse ?? 0;
        edges.push({ from, to, strength });
      }
    }

    // All discovered variables converge on the shared BUY / SELL / NEUTRAL force.
    for (let index = 0; index < domains.length; index++) {
      edges.push({ from: index, to: forceIndex, strength: attention(domains[index].key, domains[index].key) ?? Math.abs(influence(domains[index].key)), terminal: true });
    }
    return { nodes, edges };
  }
  const domain = domains[domainIndex];
  const nodes: SceneNode[] = [
    { id: domain.name, label: domain.name, point: [0, 0, 0], kind: "center", radius: 19 },
    ...fibonacciSphere(domain.feeders.length, 2.18, 0.7).map((base, i): SceneNode => {
      const value = influence(domain.key);
      return {
        id: domain.feeders[i], label: domain.feeders[i],
        point: [base[0] * (1 + Math.abs(value) * 0.12), base[1] + value * 0.38, base[2] + value * 0.28],
        kind: "feeder", radius: 9 + Math.abs(value) * 4,
      };
    }),
  ];
  const edges: SceneEdge[] = [];
  for (let from = 0; from < nodes.length; from++) for (let to = from + 1; to < nodes.length; to++) edges.push({ from, to });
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

function PersistentBacktestsPane({ onOpenMechanics }: { onOpenMechanics?: (result: QoinStatePacedBacktestResult & { execution?: QoinStatePacedExecutionSummary }) => void }) {
  const [sessions, setSessions] = useState<QoinBacktestSession[]>([]);
  const [loadError, setLoadError] = useState("");
  const [clockNow, setClockNow] = useState(() => Date.now());
  useEffect(() => {
    const timer = window.setInterval(() => setClockNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, []);
  useEffect(() => {
    let active = true;
    const refresh = async () => {
      try {
        const response = await getQoinBacktestSessions();
        if (active) { setSessions(response.items ?? []); setLoadError(""); }
      } catch (error) {
        if (active) setLoadError(error instanceof Error ? error.message : "Backtest history is unavailable.");
      }
    };
    void refresh();
    const timer = window.setInterval(() => void refresh(), 10_000);
    return () => { active = false; window.clearInterval(timer); };
  }, []);
  const formatTime = (value: number) => Number.isFinite(value) && value > 0 ? new Date(value).toLocaleString() : "—";
  return <section className="qoin-persistent-backtests" aria-label="Persistent backtests">
    <header><strong>Backtests</strong><span>Saved runs · updates automatically</span></header>
    {loadError ? <p role="status">{loadError}</p> : null}
    {sessions.length ? <ul>{sessions.map(session => {
      const latest = session.checkpoints?.[session.checkpoints.length - 1];
      const active = ["queued", "running", "recovering"].includes(session.status);
      const elapsedMs = Math.max(0, Math.min(session.duration_ms, clockNow - session.started_at_ms));
      const remainingMs = active ? Math.max(0, session.duration_ms - elapsedMs) : 0;
      const phase = Math.min(session.checkpoint_index + (active ? 1 : 0), session.checkpoint_count);
      const formatDuration = (value: number) => {
        const seconds = Math.floor(value / 1000);
        return `${Math.floor(seconds / 60)}m ${String(seconds % 60).padStart(2, "0")}s`;
      };
      return <li key={session.session_id} data-status={session.status}>
        <div><strong>{session.provider.replaceAll("_", " ").toUpperCase()}</strong><span>{session.status.toUpperCase()}</span></div>
        <small>Phase {phase}/{session.checkpoint_count} · {latest?.simulated_fills ?? 0} simulated fills · started {formatTime(session.started_at_ms)}</small>
        <small className="qoin-backtest-session-timing" aria-label="Backtest timing">Elapsed {formatDuration(elapsedMs)} · Remaining {formatDuration(remainingMs)}</small>
        {session.error ? <small role="alert">{session.error}</small> : null}
        {session.latest_result ? <small>Latest run {session.latest_result.run.run_id} · {session.latest_result.events_processed.toLocaleString()} events</small> : null}
        {session.latest_result && session.latest_result.decisions.some(item => Boolean(item.adaptive_mechanics || item.vector_trace)) && onOpenMechanics
          ? <button type="button" className="qoin-backtest-open-mechanics" onClick={() => onOpenMechanics(session.latest_result!)}>Open Mechanics</button>
          : null}
      </li>;
    })}</ul> : !loadError ? <p>No backtests have been started yet.</p> : null}
  </section>;
}

function MechanicsReportMock() {
  const metrics = [
    { label: "Net return", value: "+4.82%", tone: "positive" },
    { label: "Win rate", value: "61.4%", tone: "neutral" },
    { label: "Profit factor", value: "1.72", tone: "neutral" },
    { label: "Max drawdown", value: "2.16%", tone: "negative" },
    { label: "Simulated trades", value: "128", tone: "neutral" },
  ];
  return <section className="qoin-mechanics-report-preview" aria-label="Sample performance report">
    <header className="qoin-mechanics-report-heading">
      <div><strong>Performance report</strong><span>Preview layout · sample values only</span></div>
      <span className="qoin-mechanics-report-sample">SAMPLE ONLY</span>
    </header>
    <div className="qoin-mechanics-report-metrics">
      {metrics.map(metric => <div className="qoin-mechanics-report-metric" key={metric.label}>
        <span>{metric.label}</span><strong className={metric.tone}>{metric.value}</strong>
      </div>)}
    </div>
    <div className="qoin-mechanics-report-footnote">Illustrative figures — not live account results or a completed backtest.</div>
  </section>;
}

function terminalOutcome(decision: QoinVectorDecision | null, marketProfile: string): "BUY" | "SELL" | null {
  if (isAdaptiveReplayDecision(decision)) {
    const action = String(decision.action ?? decision.decision ?? "").toUpperCase();
    return action === "BUY" || action === "SELL" ? action : null;
  }
  const profileDecision = decision?.market_mechanics;
  if (!profileDecision || profileDecision.profile !== marketProfile) return null;
  const action = String(profileDecision.decision ?? "").toUpperCase();
  return action === "BUY" || action === "SELL" ? action : null;
}

export default function MechanicsScreen({ decision, symbol, instrumentId, market, name, historicalReplay = false, backtesting = false, replayFrames = [], onBack, onSwitchMode, onOpenBacktestMechanics, showBacktestsPane = true }: Props) {
  const mechanicsMarket = resolveMechanicsMarket(market);
  const baseDomains = MARKET_DOMAINS[mechanicsMarket];
  const [selectedDomain, setSelectedDomain] = useState<number | null>(null);
  const [chartOpen, setChartOpen] = useState(false);
  const [replayIndex, setReplayIndex] = useState(0);
  const [replayPlaying, setReplayPlaying] = useState(false);
  const [replaySpeed, setReplaySpeed] = useState(1);
  const replayFrame = historicalReplay && replayFrames.length ? replayFrames[Math.min(replayIndex, replayFrames.length - 1)] : null;
  const visibleDecision = useMemo(() => {
    // Historical mode must never fall through to the live stream. If a selected
    // backtest has no recorded replay frame, show an empty historical state.
    if (historicalReplay && !replayFrame) return null;
    if (!replayFrame) return decision;
    const source = replayFrame.decision;
    return {
      symbol,
      ...(source.engine_mechanics ?? {}),
      action: source.action,
      decision_id: source.decision_id,
      decision: source.action as QoinVectorDecision["decision"],
      score: source.score ?? undefined,
      alignment: source.alignment ?? undefined,
      angle_radians: source.angle_radians ?? undefined,
      feature_trace: source.feature_trace ?? [],
      market_mechanics: source.market_mechanics ?? null,
    } as QoinVectorDecision;
  }, [decision, replayFrame, symbol]);
  // Live and replay Mechanics both render the backend's discovered schema.
  // Known definitions provide explanatory feeder labels; unknown discovered
  // variables remain visible instead of being dropped by a market template.
  const adaptiveNames = isAdaptiveReplayDecision(visibleDecision)
    ? visibleDecision.feature_names
    : null;
  const visibleDomains = adaptiveNames
    ? adaptiveNames.map(key => baseDomains.find(domain => domain.key === key) ?? ({
        key,
        name: key.replaceAll("_", " ").replace(/\b\w/g, letter => letter.toUpperCase()),
        short: key.replaceAll("_", " "),
        feeders: [],
      }))
    : baseDomains;
  const domains = visibleDomains;
  const [executionAttempts, setExecutionAttempts] = useState<QoinDecisionExecutionAttempt[]>([]);
  const [temporalHistory, setTemporalHistory] = useState<QoinAdaptiveTemporalEvent[]>([]);
  const [edgeHistory, setEdgeHistory] = useState<QoinEdgeLifecycleObservation[]>([]);
  const [temporalCalibration, setTemporalCalibration] = useState<QoinTemporalCalibration | null>(null);
  useEffect(() => {
    let active = true;
    if (historicalReplay || !visibleDecision?.decision_id) {
      setExecutionAttempts([]);
      return () => { active = false; };
    }
    const loadExecutionAttempts = () => {
      getQoinDecisionExecutionAttempts(visibleDecision.decision_id!)
        .then(response => { if (active) setExecutionAttempts(response.items ?? []); })
        .catch(() => { if (active) setExecutionAttempts([]); });
    };
    loadExecutionAttempts();
    const timer = window.setInterval(loadExecutionAttempts, 5000);
    return () => { active = false; window.clearInterval(timer); };
  }, [historicalReplay, visibleDecision?.decision_id]);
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
    if (historicalReplay || !resolvedInstrumentId || !resolvedVenueId) {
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
  }, [decision?.market_mechanics?.instrument_id, decision?.venue, historicalReplay, instrumentId]);
  const replayExecution = replayFrame?.decision.execution ?? null;
  const result = terminalOutcome(visibleDecision, mechanicsMarket);
  const activeDomainIndex = selectedDomain == null ? null : Math.min(selectedDomain, Math.max(0, visibleDomains.length - 1));
  const activeDomain = activeDomainIndex == null ? null : visibleDomains[activeDomainIndex];
  useEffect(() => {
    if (!historicalReplay || !replayPlaying || replayFrames.length < 2) return;
    const current = replayFrames[Math.min(replayIndex, replayFrames.length - 1)];
    const next = replayFrames[replayIndex + 1];
    if (!next) { setReplayPlaying(false); return; }
    const sourceDelta = Math.max(0, next.event_ts_ms - current.event_ts_ms);
    // Preserve the recorded event-time gap at the selected playback speed.
    // Only apply a small floor for bursts of near-simultaneous source events.
    const delay = Math.max(16, sourceDelta / replaySpeed);
    const timer = window.setTimeout(() => setReplayIndex(index => Math.min(index + 1, replayFrames.length - 1)), delay);
    return () => window.clearTimeout(timer);
  }, [historicalReplay, replayPlaying, replayFrames, replayIndex, replaySpeed]);
  useEffect(() => {
    setReplayIndex(0);
    setReplayPlaying(false);
  }, [replayFrames]);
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
      <div className="qoin-vector-title"><strong>{name}</strong><span>{historicalReplay ? "BACKTEST MECHANICS" : "LIVE MECHANICS"} · {mechanicsMarket} · {visibleDomains.length} market variables</span></div>
      {historicalReplay || backtesting ? <span className="qoin-vector-backtesting-badge" role="status" aria-label={historicalReplay ? "This screen shows a backtest replay" : "A backtest is running for this instrument"}>{historicalReplay ? "BACKTESTING" : "BACKTEST RUNNING"}</span> : null}
      {result ? <span className={"qoin-vector-header-outcome " + result.toLowerCase()}>{result.toLowerCase()}</span> : null}
      {onSwitchMode ? <button type="button" className="qoin-vector-backtest-trigger" onClick={() => onSwitchMode("backtest")}>Backtest</button> : null}
      <button type="button" className="qoin-vector-chart-trigger" onClick={() => setChartOpen(true)} aria-label="Open market chart">
        <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M3 19.5h18M5 16l4-4 3 2 7-7M15 7h4v4" /></svg>
      </button>
    </header>

    {historicalReplay && !replayFrames.length ? <section className="qoin-replay-timeline empty" role="status">This backtest has no recorded Mechanics replay frames. Live market data is intentionally not substituted.</section> : null}
    {historicalReplay && replayFrames.length ? <section className="qoin-replay-timeline" aria-label="Historical replay timeline">
      <div className="qoin-replay-timeline-meta">
        <strong>Event-time replay</strong>
        <span>{replayIndex + 1} / {replayFrames.length} · {replayFrame ? new Date(replayFrame.event_ts_ms).toLocaleString() : "—"} · {replayFrame?.event_type ?? "—"} · {replayFrame?.event_id ?? "—"}</span>
        <small>{replayFrame?.state.event_count ? replayFrame.state.event_count + " source events" : "Decision snapshot"} · equity {replayFrame?.equity ? replayFrame.equity.toFixed(2) : "not recorded"} · {replayFrame?.decision.action.toUpperCase() ?? "WAIT"}</small>
      </div>
      <div className="qoin-replay-timeline-actions">
        <button type="button" onClick={() => { setReplayPlaying(false); setReplayIndex(0); }}>Reset</button>
        <button type="button" onClick={() => setReplayIndex(index => Math.max(0, index - 1))} disabled={replayIndex === 0}>Previous</button>
        <button type="button" className="primary" onClick={() => setReplayPlaying(value => !value)} disabled={replayFrames.length < 2}>{replayPlaying ? "Pause" : "Play"}</button>
        <button type="button" onClick={() => setReplayIndex(index => Math.min(replayFrames.length - 1, index + 1))} disabled={replayIndex >= replayFrames.length - 1}>Next</button>
        <label>Speed
          <select value={replaySpeed} onChange={event => setReplaySpeed(Number(event.target.value))}>
            <option value={0.25}>0.25×</option><option value={0.5}>0.5×</option><option value={1}>1×</option><option value={2}>2×</option><option value={4}>4×</option><option value={8}>8×</option>
          </select>
        </label>
      </div>
      <input className="qoin-replay-timeline-range" type="range" min={0} max={Math.max(0, replayFrames.length - 1)} value={replayIndex}
        onPointerDown={() => setReplayPlaying(false)} onChange={event => setReplayIndex(Number(event.target.value))}
        aria-label="Select historical replay event" />
    </section> : historicalReplay ? <section className="qoin-replay-timeline empty">No timestamped replay frames were returned for this run.</section> : null}

    <section className="qoin-decision-execution" aria-label="Decision execution outcome">
      <strong>{(String(visibleDecision?.decision ?? visibleDecision?.action ?? "WAIT").toUpperCase().startsWith("CLOSE") ? "CLOSE" : String(visibleDecision?.decision ?? visibleDecision?.action ?? "WAIT").toUpperCase()) + " · " + (historicalReplay ? "Simulated execution" : "Execution outcome")}</strong>
      {historicalReplay ? (
        <span>{formatReplayExecutionOutcome(replayExecution)}</span>
      ) : executionAttempts.length ? <span>{formatDecisionExecutionOutcome(executionAttempts)}</span> : <span>{visibleDecision?.decision_id ? "No execution attempt recorded." : "Decision identity unavailable."}</span>}
    </section>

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
      <FieldCanvas mode="main" domainIndex={0} onSelect={setSelectedDomain} decision={visibleDecision} domains={visibleDomains} marketProfile={mechanicsMarket} replayPositions={historicalReplay ? (replayFrame?.mechanics_3d ?? []) : undefined} />
    </section>

    <MechanicsReportMock />

    {showBacktestsPane ? <PersistentBacktestsPane onOpenMechanics={onOpenBacktestMechanics} /> : null}

    {historicalReplay && visibleDecision?.feature_trace?.length ? <section className="qoin-replay-feature-trace" aria-label="Historical replay engine trace">
      <header><strong>Historical engine trace</strong><span>{visibleDecision.input_event?.event_type ?? "Replay decision"} · {visibleDecision.input_event?.event_id ?? "source event not returned"}</span></header>
      <div className="trace-table-wrap"><table className="trace-table"><thead><tr><th>Feature</th><th>Raw input</th><th>Normalized</th><th>Directional contribution</th></tr></thead>
        <tbody>{visibleDecision.feature_trace.map(item=><tr key={item.name}><td>{item.name.replaceAll("_"," ")}</td><td>{item.raw_value.toPrecision(5)}</td><td>{item.normalized_value.toFixed(5)}</td><td>{item.directional_contribution == null ? "—" : item.directional_contribution.toFixed(5)}</td></tr>)}</tbody></table></div>
    </section> : null}

    {chartOpen ? createPortal(<div className="qoin-chart-sheet-backdrop" data-modal-zone="mechanics" style={getMechanicsModalOwnerStyle() as CSSProperties} role="presentation" onMouseDown={event => { if (event.target === event.currentTarget) setChartOpen(false); }}>
      <section className="qoin-chart-sheet" role="dialog" aria-modal="true" aria-label={name + " price chart"}>
        <header className="qoin-chart-sheet-header"><div><span>MARKET CHART</span><strong>{name}</strong></div><button type="button" onClick={() => setChartOpen(false)} aria-label="Close chart">×</button></header>
        <div className="qoin-chart-sheet-content"><TradingChart symbol={symbol} market={market} name={name} mode={historicalReplay ? "backtest" : "live"} /></div>
      </section>
    </div>, document.body) : null}

    {activeDomain ? createPortal(<div className="qoin-vector-modal-backdrop" data-modal-zone="mechanics" style={getMechanicsModalOwnerStyle() as CSSProperties} role="presentation" onMouseDown={(event) => { if (event.target === event.currentTarget) setSelectedDomain(null); }}>
      <section className="qoin-vector-modal" role="dialog" aria-modal="true" aria-label={activeDomain.name + " feeder field"}>
        <header className="qoin-vector-modal-header"><div><span>FEEDER GEOMETRY · SPACING 3</span><h2>{activeDomain.name}</h2><p>{activeDomain.feeders.length ? `Center vector plus ${activeDomain.feeders.length} defined feeders · each feeder connects to the center and other feeders.` : "No feeder definitions are currently published for this discovered variable."}</p></div><button type="button" onClick={() => setSelectedDomain(null)} aria-label="Close feeder modal">×</button></header>
        <FieldCanvas mode="feeder" domainIndex={selectedDomain ?? 0} decision={visibleDecision} domains={domains} marketProfile={mechanicsMarket} replayPositions={historicalReplay ? [] : undefined} />
        <footer className="qoin-vector-modal-foot"><span><i className="qoin-vector-key center" /> Mainstream center</span><span><i className="qoin-vector-key feeder" /> Feeder variables</span><strong>{activeDomain.feeders.length} feeders · {activeDomain.feeders.length * (activeDomain.feeders.length + 1) / 2} edges · no self-loops</strong></footer>
      </section>
    </div>, document.body) : null}

  </main>;
}
