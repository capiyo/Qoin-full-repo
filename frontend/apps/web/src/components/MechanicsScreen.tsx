import { useEffect, useMemo, useRef, useState } from "react";
import { simulateQoinMechanics3D, type QoinReplayFrame, type QoinVectorDecision, type QoinMarketState } from "@qoin/core";
import TradingChart from "./TradingChart";
import LiveTradingPanel from "./LiveTradingPanel";
import "./VectorFieldMechanics.css";

type Props = {
  decision: QoinVectorDecision | null;
  marketState?: QoinMarketState | null;
  streamStatus: string;
  symbol: string;
  instrumentId?: string;
  market: string;
  name: string;
  demo?: boolean;
  historicalReplay?: boolean;
  replayFrames?: QoinReplayFrame[];
  onBack: () => void;
};
type Vec3 = [number, number, number];
type Domain = { name: string; short: string; feeders: string[] };
type SceneNode = { id: string; label: string; point: Vec3; kind: "main" | "center" | "feeder"; radius: number };
type SceneEdge = { from: number; to: number; strength?: number };

const DOMAINS: Domain[] = [
  { name: "Order Flow Imbalance", short: "Order flow", feeders: ["Aggressor buy volume", "Aggressor sell volume", "Signed trade volume", "Trade-size imbalance", "Quote-side pressure", "Cumulative volume delta"] },
  { name: "Liquidity Imbalance", short: "Liquidity", feeders: ["Bid depth", "Ask depth", "Depth imbalance", "Bid-ask spread", "Liquidity replenishment", "Liquidity withdrawal"] },
  { name: "Volatility", short: "Volatility", feeders: ["EWMA absolute return", "Realized range", "Return dispersion", "Volatility regime", "Volatility acceleration", "Shock sensitivity"] },
  { name: "Funding Pressure", short: "Funding", feeders: ["Current funding rate", "Funding acceleration", "Funding persistence", "Long-side carry", "Short-side carry", "Funding divergence"] },
  { name: "Open Interest Change", short: "Open interest", feeders: ["Current open interest", "Absolute OI change", "Relative OI change", "Price-OI divergence", "Position build-up", "Position reduction"] },
  { name: "Liquidation Pressure", short: "Liquidations", feeders: ["Long liquidations", "Short liquidations", "Liquidation intensity", "Long-side cascade", "Short-side cascade", "Forced-flow imbalance"] },
  { name: "Basis", short: "Basis", feeders: ["Spot-futures basis", "Annualized basis", "Basis change", "Basis dispersion", "Carry pressure", "Cross-venue basis"] },
];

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
function makeScene(mode: "main" | "feeder", domainIndex: number, decision: QoinVectorDecision | null): { nodes: SceneNode[]; edges: SceneEdge[] } {
  const attended = decision?.attended_features ?? [];
  const influence = (index: number) => {
    const value = attended[index];
    return typeof value === "number" && Number.isFinite(value) ? Math.max(-1, Math.min(1, value)) : 0;
  };
  const attention = (from: number, to: number) => {
    const value = decision?.attention?.[from]?.[to];
    return typeof value === "number" && Number.isFinite(value) ? Math.max(0, Math.min(1, value)) : undefined;
  };
  if (mode === "main") {
    const positions = fibonacciSphere(7, 2.45, 0.42);
    const nodes = DOMAINS.map((domain, i): SceneNode => {
      const value = influence(i);
      const base = positions[i];
      return {
        id: domain.name, label: domain.name,
        point: [base[0] * (1 + Math.abs(value) * 0.16), base[1] + value * 0.48, base[2] + value * 0.34],
        kind: "main", radius: 14 + Math.abs(value) * 5,
      };
    });
    const edges: SceneEdge[] = [];
    for (let from = 0; from < nodes.length; from++) for (let to = from + 1; to < nodes.length; to++) edges.push({ from, to, strength: attention(from, to) });
    return { nodes, edges };
  }
  const domain = DOMAINS[domainIndex];
  const nodes: SceneNode[] = [
    { id: domain.name, label: domain.name, point: [0, 0, 0], kind: "center", radius: 19 },
    ...fibonacciSphere(domain.feeders.length, 2.18, 0.7).map((base, i): SceneNode => {
      const value = influence((domainIndex + i) % 7);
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

function FieldCanvas({ mode, domainIndex, resolving, onSelect, decision, replayPositions }: {
  mode: "main" | "feeder";
  domainIndex: number;
  resolving: boolean;
  onSelect?: (index: number) => void;
  decision: QoinVectorDecision | null;
  replayPositions?: QoinReplayFrame["mechanics_3d"];
}) {
  const hostRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const labelRefs = useRef<(HTMLSpanElement | null)[]>([]);
  const selectRef = useRef(onSelect);
  selectRef.current = onSelect;
  const scene = useMemo(() => makeScene(mode, domainIndex, decision), [mode, domainIndex, decision]);
  const [simulatedPoints, setSimulatedPoints] = useState<Record<number, Vec3> | null>(null);

  useEffect(() => {
    let active = true;
    setSimulatedPoints(null);
    if (replayPositions !== undefined || !decision || !scene.nodes.length) return () => { active = false; };
    const particles = scene.nodes.map((node, index) => ({
      id: index + 1, x: node.point[0], y: node.point[1], z: node.point[2],
      weight: node.kind === "center" || node.kind === "main" ? 1.2 : 1,
    }));
    const vector = decision.decision_vector;
    const finite = (value: number | undefined) => typeof value === "number" && Number.isFinite(value) ? value : 0;
    simulateQoinMechanics3D(particles, {
      bullish: finite(vector?.[0]), bearish: finite(vector?.[1]),
      structural: finite(decision.interaction_contribution),
      iterations: 24, repulsion: 0.012, damping: 0.88,
    }).then(result => {
      if (!active || result.execution_authorized || result.engine !== "qoin-vector-motion-3d-v1") return;
      const next: Record<number, Vec3> = {};
      for (const particle of result.particles) next[particle.id] = [particle.x, particle.y, particle.z];
      setSimulatedPoints(next);
    }).catch(() => {
      // Preserve the engine-derived static layout when the authenticated
      // simulation endpoint is unavailable; never fabricate a result.
    });
    return () => { active = false; };
  }, [decision, scene, replayPositions]);

  const replayPointMap = useMemo(() => replayPositions?.length
    ? Object.fromEntries(replayPositions.map(point => [point.id, [point.x, point.y, point.z] as Vec3]))
    : null, [replayPositions]);
  const activePoints = replayPointMap ?? simulatedPoints;
  const renderScene = useMemo(() => activePoints ? ({
    nodes: scene.nodes.map((node, index) => ({ ...node, point: activePoints[index + 1] ?? node.point })),
    edges: scene.edges,
  }) : scene, [scene, activePoints]);

  useEffect(() => {
    const host = hostRef.current;
    const canvas = canvasRef.current;
    if (!host || !canvas) return;
    const gl = canvas.getContext("webgl", { alpha: true, antialias: true, powerPreference: "high-performance" });
    if (!gl) return;

    const vertexSource = \`
      attribute vec3 aPosition;
      attribute vec4 aColor;
      attribute float aSize;
      uniform float uYaw;
      uniform float uPitch;
      uniform float uZoom;
      uniform vec2 uViewport;
      varying vec4 vColor;
      void main() {
        float cy = cos(uYaw), sy = sin(uYaw);
        float cx = cos(uPitch), sx = sin(uPitch);
        float x = aPosition.x * cy - aPosition.z * sy;
        float z1 = aPosition.x * sy + aPosition.z * cy;
        float y = aPosition.y * cx - z1 * sx;
        float z = aPosition.y * sx + z1 * cx;
        float depth = max(1.0, 5.9 + z);
        float aspect = max(0.25, uViewport.x / max(1.0, uViewport.y));
        gl_Position = vec4((x * 1.85 * uZoom) / (depth * aspect), (y * 1.85 * uZoom) / depth, z / 14.0, 1.0);
        gl_PointSize = max(2.0, aSize * min(uViewport.x, uViewport.y) * 0.015 * uZoom / depth);
        vColor = aColor;
      }
    \`;
    const fragmentSource = \`
      precision mediump float;
      varying vec4 vColor;
      uniform float uRoundPoints;
      void main() {
        float edge = 1.0;
        if (uRoundPoints > 0.5) {
          vec2 p = gl_PointCoord - vec2(0.5);
          float r = length(p);
          if (r > 0.5) discard;
          edge = 1.0 - smoothstep(0.39, 0.5, r);
        }
        gl_FragColor = vec4(vColor.rgb, vColor.a * edge);
      }
    \`;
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
    let program: WebGLProgram;
    try {
      const vertex = compile(gl.VERTEX_SHADER, vertexSource);
      const fragment = compile(gl.FRAGMENT_SHADER, fragmentSource);
      const linked = gl.createProgram();
      if (!linked) throw new Error("WebGL program allocation failed");
      gl.attachShader(linked, vertex); gl.attachShader(linked, fragment); gl.linkProgram(linked);
      gl.deleteShader(vertex); gl.deleteShader(fragment);
      if (!gl.getProgramParameter(linked, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(linked) || "WebGL program link failed");
      program = linked;
    } catch {
      return;
    }
    const buffer = gl.createBuffer();
    if (!buffer) { gl.deleteProgram(program); return; }
    const position = gl.getAttribLocation(program, "aPosition");
    const color = gl.getAttribLocation(program, "aColor");
    const size = gl.getAttribLocation(program, "aSize");
    const yawUniform = gl.getUniformLocation(program, "uYaw");
    const pitchUniform = gl.getUniformLocation(program, "uPitch");
    const zoomUniform = gl.getUniformLocation(program, "uZoom");
    const viewportUniform = gl.getUniformLocation(program, "uViewport");
    const roundPointsUniform = gl.getUniformLocation(program, "uRoundPoints");
    gl.useProgram(program);
    gl.enable(gl.BLEND); gl.blendFunc(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA);
    gl.enable(gl.DEPTH_TEST); gl.depthFunc(gl.LEQUAL);
    let width = 0, height = 0, dpr = 1, yaw = -0.48, pitch = 0.28, zoom = 1, raf = 0;
    let drag: { x: number; y: number; lastX: number; lastY: number; moved: boolean } | null = null;
    const project = (point: Vec3) => {
      const cy = Math.cos(yaw), sy = Math.sin(yaw), cx = Math.cos(pitch), sx = Math.sin(pitch);
      const x = point[0] * cy - point[2] * sy;
      const z1 = point[0] * sy + point[2] * cy;
      const y = point[1] * cx - z1 * sx;
      const z = point[1] * sx + z1 * cx;
      const depth = Math.max(1, 5.9 + z);
      const unit = Math.min(width, height) * 0.925 * zoom / depth;
      return { x: width / 2 + x * unit, y: height / 2 - y * unit, z };
    };
    const controlPoint = (a: Vec3, b: Vec3, index: number): Vec3 => {
      const direction = normalize([b[0] - a[0], b[1] - a[1], b[2] - a[2]]);
      let normal = normalize(cross(direction, [0.23, 1, 0.31]));
      if (!Number.isFinite(normal[0]) || Math.hypot(...normal) < 0.1) normal = normalize(cross(direction, [1, 0, 0]));
      const outward = normalize(midpoint(a, b));
      return add(midpoint(a, b), add(scale3(normal, (mode === "main" ? 0.42 : 0.52) * (index % 2 ? -1 : 1)), scale3(outward, 0.12)));
    };
    const bezier = (a: Vec3, c: Vec3, b: Vec3, t: number): Vec3 => {
      const u = 1 - t;
      return add(add(scale3(a, u * u), scale3(c, 2 * u * t)), scale3(b, t * t));
    };
    const drawBatch = (vertices: number[], primitive: number) => {
      if (!vertices.length) return;
      gl.bindBuffer(gl.ARRAY_BUFFER, buffer);
      gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(vertices), gl.DYNAMIC_DRAW);
      const stride = 8 * Float32Array.BYTES_PER_ELEMENT;
      gl.enableVertexAttribArray(position); gl.vertexAttribPointer(position, 3, gl.FLOAT, false, stride, 0);
      gl.enableVertexAttribArray(color); gl.vertexAttribPointer(color, 4, gl.FLOAT, false, stride, 3 * Float32Array.BYTES_PER_ELEMENT);
      gl.enableVertexAttribArray(size); gl.vertexAttribPointer(size, 1, gl.FLOAT, false, stride, 7 * Float32Array.BYTES_PER_ELEMENT);
      gl.uniform1f(roundPointsUniform, primitive === gl.POINTS ? 1 : 0);
      gl.drawArrays(primitive, 0, vertices.length / 8);
    };
    const append = (target: number[], point: Vec3, rgba: [number, number, number, number], pointSize: number) => {
      target.push(point[0], point[1], point[2], rgba[0], rgba[1], rgba[2], rgba[3], pointSize);
    };
    const draw = (time: number) => {
      if (!width || !height) return;
      gl.viewport(0, 0, canvas.width, canvas.height);
      gl.clearColor(0.018, 0.035, 0.068, 0);
      gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
      gl.useProgram(program);
      gl.uniform1f(yawUniform, yaw); gl.uniform1f(pitchUniform, pitch); gl.uniform1f(zoomUniform, zoom);
      gl.uniform2f(viewportUniform, width, height);

      const lines: number[] = [];
      for (let plane = 0; plane < 3; plane++) {
        const guide: Vec3[] = [];
        for (let step = 0; step <= 96; step++) {
          const angle = step / 96 * Math.PI * 2, r = 2.85;
          guide.push(plane === 0 ? [Math.cos(angle) * r, Math.sin(angle) * r * 0.55, 0]
            : plane === 1 ? [Math.cos(angle) * r * 0.55, 0, Math.sin(angle) * r]
            : [0, Math.cos(angle) * r, Math.sin(angle) * r * 0.55]);
        }
        for (let i = 0; i < guide.length - 1; i++) {
          append(lines, guide[i], [0.22, 0.43, 0.66, 0.17], 1);
          append(lines, guide[i + 1], [0.22, 0.43, 0.66, 0.17], 1);
        }
      }

      const pulses: number[] = [];
      renderScene.edges.forEach((edge, index) => {
        const a = renderScene.nodes[edge.from].point, b = renderScene.nodes[edge.to].point;
        const control = controlPoint(a, b, index);
        const strength = edge.strength == null ? 0.34 : Math.max(0, Math.min(1, edge.strength));
        const alpha = Math.max(0.08, Math.min(0.58, 0.16 + strength * 0.38));
        for (let step = 0; step < 24; step++) {
          append(lines, bezier(a, control, b, step / 24), mode === "main" ? [0.32, 0.62, 0.91, alpha] : [0.91, 0.68, 0.31, alpha]);
          append(lines, bezier(a, control, b, (step + 1) / 24), mode === "main" ? [0.32, 0.62, 0.91, alpha] : [0.91, 0.68, 0.31, alpha]);
        }
        if (resolving && mode === "main") {
          const t = (time * 0.00034 + index * 0.071) % 1;
          append(pulses, bezier(a, control, b, t), [0.68, 0.86, 1, 0.95], 4.2);
        }
      });
      drawBatch(lines, gl.LINES);

      const points: number[] = [];
      renderScene.nodes.forEach((node) => {
        const main = node.kind !== "feeder";
        const rgba: [number, number, number, number] = main ? [0.22, 0.66, 0.98, 0.96] : [0.96, 0.72, 0.29, 0.96];
        append(points, node.point, [rgba[0], rgba[1], rgba[2], 0.18], node.radius * 3.3);
        append(points, node.point, rgba, node.radius * 1.25);
      });
      drawBatch(points, gl.POINTS);
      drawBatch(pulses, gl.POINTS);

      renderScene.nodes.forEach((node, index) => {
        const label = labelRefs.current[index];
        if (!label) return;
        const p = project(node.point);
        label.style.transform = \`translate3d(\${p.x}px,\${p.y + node.radius + 8}px,0) translate(-50%,-50%)\`;
        label.style.opacity = String(Math.max(0.48, Math.min(1, 1.1 - Math.max(0, p.z) * 0.045)));
      });
    };
    const resize = () => {
      const rect = host.getBoundingClientRect();
      width = rect.width; height = rect.height; dpr = Math.min(2, window.devicePixelRatio || 1);
      if (!width || !height) return;
      canvas.width = Math.round(width * dpr); canvas.height = Math.round(height * dpr);
      canvas.style.width = \`\${width}px\`; canvas.style.height = \`\${height}px\`;
      draw(performance.now());
    };
    const hitTest = (x: number, y: number) => {
      let best = -1, distance = 34;
      renderScene.nodes.forEach((node, index) => {
        const p = project(node.point);
        const d = Math.hypot(p.x - x, p.y - y);
        if (d < distance) { distance = d; best = index; }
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
        const rect = host.getBoundingClientRect();
        const index = hitTest(event.clientX - rect.left, event.clientY - rect.top);
        if (index >= 0) selectRef.current?.(index);
      }
      drag = null;
    };
    const wheel = (event: WheelEvent) => {
      event.preventDefault();
      zoom = Math.max(0.72, Math.min(1.5, zoom * (event.deltaY > 0 ? 0.94 : 1.06)));
      draw(performance.now());
    };
    canvas.addEventListener("pointerdown", pointerDown);
    canvas.addEventListener("pointermove", pointerMove);
    canvas.addEventListener("pointerup", pointerUp);
    canvas.addEventListener("pointercancel", pointerUp);
    canvas.addEventListener("wheel", wheel, { passive: false });
    const observer = new ResizeObserver(resize);
    observer.observe(host); resize();
    if (resolving) {
      const tick = (now: number) => { draw(now); raf = window.requestAnimationFrame(tick); };
      raf = window.requestAnimationFrame(tick);
    }
    return () => {
      observer.disconnect();
      if (raf) window.cancelAnimationFrame(raf);
      canvas.removeEventListener("pointerdown", pointerDown);
      canvas.removeEventListener("pointermove", pointerMove);
      canvas.removeEventListener("pointerup", pointerUp);
      canvas.removeEventListener("pointercancel", pointerUp);
      canvas.removeEventListener("wheel", wheel);
      gl.deleteBuffer(buffer); gl.deleteProgram(program);
    };
  }, [renderScene, mode, resolving]);

  return <div ref={hostRef} className="qoin-vector-field-canvas" role="img" aria-label={mode === "main" ? "WebGL three-dimensional field of seven interconnected vectors. Select a node to inspect its feeders." : "WebGL three-dimensional feeder field."}>
    <canvas ref={canvasRef} className="qoin-vector-webgl-surface" aria-hidden="true" />
    <div className="qoin-vector-webgl-labels" aria-hidden="true">
      {renderScene.nodes.map((node, index) => <span key={node.id} ref={element => { labelRefs.current[index] = element; }} className={"qoin-vector-webgl-label " + (node.kind === "feeder" ? "feeder" : "main")}>{node.label.length > 25 ? node.label.slice(0, 23) + "…" : node.label}</span>)}
    </div>
    <span className="qoin-vector-webgl-mode">{mode === "main" ? "WEBGL 3D VECTOR FIELD · 7 DOMAINS" : "WEBGL 3D FEEDER FIELD · COMPLETE K7"}</span>
  </div>;
}

function terminalOutcome(decision: QoinVectorDecision | null): "BUY" | "SELL" | null {
  if (!decision) return null;
  const action = String(decision.decision ?? decision.action ?? "").toUpperCase();
  return action === "BUY" || action === "SELL" ? action : null;
}

export default function MechanicsScreen({ decision, marketState, streamStatus, symbol, instrumentId, market, name, demo = false, historicalReplay = false, replayFrames = [], onBack }: Props) {
  const [selectedDomain, setSelectedDomain] = useState<number | null>(null);
  const [marketOpen, setMarketOpen] = useState(false);
  const [resolving, setResolving] = useState(false);
  const [resolved, setResolved] = useState(false);
  const [replayIndex, setReplayIndex] = useState(0);
  const [replayPlaying, setReplayPlaying] = useState(false);
  const [replaySpeed, setReplaySpeed] = useState(1);
  const replayFrame = historicalReplay && replayFrames.length ? replayFrames[Math.min(replayIndex, replayFrames.length - 1)] : null;
  const visibleDecision = useMemo(() => {
    if (!replayFrame) return decision;
    const source = replayFrame.decision;
    return {
      symbol,
      ...(source.engine_mechanics ?? {}),
      action: source.action,
      decision: source.action as QoinVectorDecision["decision"],
      score: source.score ?? undefined,
      alignment: source.alignment ?? undefined,
      angle_radians: source.angle_radians ?? undefined,
      feature_trace: source.feature_trace ?? [],
    } as QoinVectorDecision;
  }, [decision, replayFrame, symbol]);
  const result = terminalOutcome(visibleDecision);
  const lastPrice = replayFrame?.state.last_price ?? marketState?.last_price;
  const resolveTimer = useRef<number | null>(null);
  const activeDomain = selectedDomain == null ? null : DOMAINS[selectedDomain];

  useEffect(() => () => { if (resolveTimer.current != null) window.clearTimeout(resolveTimer.current); }, []);
  useEffect(() => {
    if (!historicalReplay || !replayPlaying || replayFrames.length < 2) return;
    const current = replayFrames[Math.min(replayIndex, replayFrames.length - 1)];
    const next = replayFrames[replayIndex + 1];
    if (!next) { setReplayPlaying(false); return; }
    const sourceDelta = Math.max(0, next.event_ts_ms - current.event_ts_ms);
    const delay = Math.max(35, Math.min(1200, sourceDelta / replaySpeed));
    const timer = window.setTimeout(() => setReplayIndex(index => Math.min(index + 1, replayFrames.length - 1)), delay);
    return () => window.clearTimeout(timer);
  }, [historicalReplay, replayPlaying, replayFrames, replayIndex, replaySpeed]);
  useEffect(() => {
    setReplayIndex(0);
    setReplayPlaying(false);
  }, [replayFrames]);
  useEffect(() => {
    if (selectedDomain == null) return;
    const close = (event: KeyboardEvent) => { if (event.key === "Escape") setSelectedDomain(null); };
    window.addEventListener("keydown", close); return () => window.removeEventListener("keydown", close);
  }, [selectedDomain]);
  const runResolve = () => {
    if (!result || resolving) return;
    setResolved(false); setResolving(true);
    if (resolveTimer.current != null) window.clearTimeout(resolveTimer.current);
    resolveTimer.current = window.setTimeout(() => { setResolving(false); setResolved(true); }, 1850);
  };
  const streamLabel = historicalReplay ? "HISTORICAL REPLAY" : streamStatus === "connected" ? "LIVE STREAM CONNECTED" : streamStatus.toUpperCase().replaceAll("_", " ");

  return <main className="qoin-mechanics-screen qoin-vector-field-screen" aria-label="Instrument vector mechanics">
    <header className="qoin-vector-field-header">
      <button type="button" className="qoin-vector-back" onClick={onBack} aria-label="Back to instruments">←</button>
      <div className="qoin-vector-title"><strong>{name}</strong><span>{symbol} · {streamLabel}{lastPrice != null ? " · " + lastPrice.toFixed(2) : ""}</span></div>
      <div className="qoin-vector-header-actions">
        <button type="button" className="qoin-vector-quiet" onClick={() => setMarketOpen(true)}>Market data</button>
        <button type="button" className="qoin-vector-quiet" onClick={() => { setResolved(false); setResolving(false); runResolve(); }} disabled={!result || resolving}>Resolve 3D</button>
      </div>
    </header>

    {historicalReplay && replayFrames.length ? <section className="qoin-replay-timeline" aria-label="Historical replay timeline">
      <div className="qoin-replay-timeline-meta">
        <strong>EVENT-TIME REPLAY</strong>
        <span>{replayIndex + 1} / {replayFrames.length} · {replayFrame ? new Date(replayFrame.event_ts_ms).toLocaleString() : "—"} · {replayFrame?.event_type ?? "—"} · {replayFrame?.event_id ?? "—"}</span>
        <small>{replayFrame?.state.event_count ?? 0} source events · equity {replayFrame?.equity.toFixed(2) ?? "—"} · {replayFrame?.decision.action.toUpperCase() ?? "WAIT"}</small>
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

    <section className={"qoin-vector-field-stage" + (resolving ? " is-resolving" : "")}>
      <div className="qoin-vector-stage-heading"><div><span>MAINSTREAM FIELD</span><h1>Seven interconnected vectors</h1><p>Drag to orbit · scroll to zoom · select any blue node to open its feeder field.</p></div><small>3D VECTOR SPACE · SPATIAL RESOLUTION</small></div>
      <FieldCanvas mode="main" domainIndex={0} resolving={resolving} onSelect={setSelectedDomain} decision={visibleDecision} replayPositions={historicalReplay ? (replayFrame?.mechanics_3d ?? []) : undefined} />
      <div className="qoin-vector-stage-foot"><span><i className="qoin-vector-key main" /> Mainstream vector</span><span>49 pointers · 42 cross-vector + 7 self-interactions</span><span>{historicalReplay ? (replayFrame?.mechanics_3d.length ? "Timestamped replay geometry · server-computed per event" : "Mechanics unavailable for this event · no synthetic weights") : "Engine-weighted geometry · no local outcomes"}</span></div>
    </section>

    <section className="qoin-vector-terminal" aria-live="polite">
      <div className="qoin-vector-terminal-copy"><span>3D SPATIAL FUNCTION</span><strong>{resolved && result ? "Engine field resolved" : resolving ? "Resolving spatial field…" : "Terminal resolution"}</strong><small>{historicalReplay ? "Historical engine output from the selected replay. Only values returned by the replay are shown; unavailable geometry inputs are not reconstructed." : resolved ? "Terminal outcome returned by the Qoin engine decision. The 3D geometry is shaped by engine attended features and attention weights." : "The live engine decision drives the spatial field. BUY / SELL appears only at the terminal output."}</small></div>
      <div className="qoin-vector-terminal-action">
        {resolved && result ? <div className={"qoin-vector-outcome " + result.toLowerCase()}>{result}</div> : <button type="button" onClick={runResolve} disabled={!result || resolving}>{resolving ? "Resolving…" : "Run 3D resolve"}</button>}
      </div>
      {resolving ? <div className="qoin-vector-progress-track"><i /></div> : null}
      {!result ? <small className="qoin-vector-no-result">Waiting for a valid engine decision; no terminal output is fabricated.</small> : null}
      {resolved ? <small className="qoin-vector-research-note">{"Qoin engine decision · no order submitted · score " + (visibleDecision?.score?.toFixed(5) ?? "—")}</small> : null}
    </section>

    {historicalReplay && visibleDecision?.feature_trace?.length ? <section className="qoin-replay-feature-trace" aria-label="Historical replay engine trace">
      <header><strong>Historical engine trace</strong><span>{visibleDecision.input_event?.event_type ?? "Replay decision"} · {visibleDecision.input_event?.event_id ?? "source event not returned"}</span></header>
      <div className="trace-table-wrap"><table className="trace-table"><thead><tr><th>Feature</th><th>Raw input</th><th>Normalized</th><th>Directional contribution</th></tr></thead>
        <tbody>{visibleDecision.feature_trace.map(item=><tr key={item.name}><td>{item.name.replaceAll("_"," ")}</td><td>{item.raw_value.toPrecision(5)}</td><td>{item.normalized_value.toFixed(5)}</td><td>{item.directional_contribution == null ? "—" : item.directional_contribution.toFixed(5)}</td></tr>)}</tbody></table></div>
    </section> : null}

    {activeDomain ? <div className="qoin-vector-modal-backdrop" role="presentation" onMouseDown={(event) => { if (event.target === event.currentTarget) setSelectedDomain(null); }}>
      <section className="qoin-vector-modal" role="dialog" aria-modal="true" aria-label={activeDomain.name + " feeder field"}>
        <header className="qoin-vector-modal-header"><div><span>FEEDER GEOMETRY · SPACING 3</span><h2>{activeDomain.name}</h2><p>Center vector plus six feeder variables · every feeder connects to the center and all other feeders.</p></div><button type="button" onClick={() => setSelectedDomain(null)} aria-label="Close feeder modal">×</button></header>
        <FieldCanvas mode="feeder" domainIndex={selectedDomain ?? 0} resolving={false} decision={visibleDecision} replayPositions={historicalReplay ? [] : undefined} />
        <footer className="qoin-vector-modal-foot"><span><i className="qoin-vector-key center" /> Mainstream center</span><span><i className="qoin-vector-key feeder" /> Feeder variables</span><strong>6 feeders · 21 edges · no self-loops</strong></footer>
      </section>
    </div> : null}

    {marketOpen ? <div className="qoin-vector-modal-backdrop" role="presentation" onMouseDown={(event) => { if (event.target === event.currentTarget) setMarketOpen(false); }}>
      <section className="qoin-vector-market-modal" role="dialog" aria-modal="true" aria-label="Market data">
        <header className="qoin-vector-modal-header"><div><span>MARKET CONTEXT</span><h2>{name} · {symbol}</h2><p>Existing market chart and broker controls.</p></div><button type="button" onClick={() => setMarketOpen(false)} aria-label="Close market data">×</button></header>
        <TradingChart symbol={symbol} market={market} name={name} />
        {historicalReplay ? <small className="qoin-vector-research-note">Historical replay · broker execution is disabled. This view is read-only.</small> : demo ? <small className="qoin-vector-research-note">Demo instrument · broker execution controls are disabled for mock data.</small> : <LiveTradingPanel symbol={instrumentId || symbol} name={name} />}
      </section>
    </div> : null}
  </main>;
}
