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
  demoPrice?: number;
  historicalReplay?: boolean;
  replayFrames?: QoinReplayFrame[];
  onBack: () => void;
  onSwitchMode?: (mode: "live" | "backtest") => void;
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

function FieldCanvas({ mode, domainIndex, resolving, onSelect, decision, marketState, replayPositions }: {
  mode: "main" | "feeder";
  domainIndex: number;
  resolving: boolean;
  onSelect?: (index: number) => void;
  decision: QoinVectorDecision | null;
  marketState?: QoinMarketState | null;
  replayPositions?: QoinReplayFrame["mechanics_3d"];
}) {
  const hostRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const labelRefs = useRef<(HTMLSpanElement | null)[]>([]);
  const selectRef = useRef(onSelect);
  selectRef.current = onSelect;
  const scene = useMemo(() => makeScene(mode, domainIndex, decision), [mode, domainIndex, decision]);
  const [simulatedPoints, setSimulatedPoints] = useState<Record<number, Vec3> | null>(null);

  const latestSimulationInput = useRef<{ decision: QoinVectorDecision; marketState?: QoinMarketState | null; scene: typeof scene } | null>(null);
  const simulationTimer = useRef<number | null>(null);
  const simulationGeneration = useRef(0);
  useEffect(() => {
    if (replayPositions !== undefined || !decision || !scene.nodes.length) {
      latestSimulationInput.current = null;
      simulationGeneration.current += 1;
      if (simulationTimer.current !== null) window.clearTimeout(simulationTimer.current);
      simulationTimer.current = null;
      setSimulatedPoints(null);
      return;
    }
    latestSimulationInput.current = { decision, marketState, scene };
    simulationGeneration.current += 1;
    // True trailing throttle: keep one timer alive while ticks arrive, and
    // consume the newest snapshot at ~10 Hz without starving on busy feeds.
    if (simulationTimer.current !== null) return;
    simulationTimer.current = window.setTimeout(() => {
      simulationTimer.current = null;
      const input = latestSimulationInput.current;
      if (!input) return;
      const generation = ++simulationGeneration.current;
      const finite = (value: number | null | undefined) => typeof value === "number" && Number.isFinite(value) ? value : 0;
      const clamp = (value: number, limit = 1) => Math.max(-limit, Math.min(limit, value));
      const flow = clamp(finite(input.marketState?.order_flow_imbalance));
      const liquidity = clamp(finite(input.marketState?.liquidity_imbalance));
      const volatility = clamp(finite(input.marketState?.ewma_abs_return) * 100);
      const funding = clamp(finite(input.marketState?.funding_rate) * 100);
      const openInterest = clamp(finite(input.marketState?.open_interest_change));
      const liquidation = clamp(finite(input.marketState?.liquidation_pressure));
      const basis = clamp(finite(input.marketState?.basis_bps) / 100);
      const structural = clamp((flow + liquidity + volatility + funding + openInterest + liquidation + basis) / 7);
      const particles = input.scene.nodes.map((node, index) => ({
        id: index + 1,
        x: node.point[0] + flow * 0.035 * (index % 2 ? 1 : -1),
        y: node.point[1] + liquidity * 0.035 * (index % 3 ? 1 : -1),
        z: node.point[2] + (volatility + liquidation) * 0.018,
        weight: (node.kind === "center" || node.kind === "main" ? 1.2 : 1) + Math.abs(openInterest) * 0.08,
      }));
      const vector = input.decision.decision_vector;
      simulateQoinMechanics3D(particles, {
        bullish: finite(vector?.[0]), bearish: finite(vector?.[1]),
        structural: clamp(structural + finite(input.decision.interaction_contribution)),
        iterations: 24, repulsion: 0.012, damping: 0.88,
      }).then(result => {
        if (generation !== simulationGeneration.current || result.execution_authorized || result.engine !== "qoin-vector-motion-3d-v1") return;
        const next: Record<number, Vec3> = {};
        for (const particle of result.particles) next[particle.id] = [particle.x, particle.y, particle.z];
        setSimulatedPoints(next);
      }).catch(() => {
        // Preserve the last valid geometry; never fabricate a simulation result.
      });
    }, 100);
  }, [decision, marketState, scene, replayPositions]);
  useEffect(() => () => {
    latestSimulationInput.current = null;
    simulationGeneration.current += 1;
    if (simulationTimer.current !== null) window.clearTimeout(simulationTimer.current);
  }, []);

  const replayPointMap = useMemo(() => replayPositions?.length
    ? Object.fromEntries(replayPositions.map(point => [point.id, [point.x, point.y, point.z] as Vec3]))
    : null, [replayPositions]);
  const activePoints = replayPointMap ?? simulatedPoints;
  const renderScene = useMemo(() => activePoints ? ({
    nodes: scene.nodes.map((node, index) => ({ ...node, point: activePoints[index + 1] ?? node.point })),
    edges: scene.edges,
  }) : scene, [scene, activePoints]);
  const renderSceneRef = useRef(renderScene);
  renderSceneRef.current = renderScene;
  const drawRef = useRef<((time: number) => void) | null>(null);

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
      const distance = 7.2 / zoom;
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
    const draw = (time: number) => {
      if (!width || !height) return;
      updateCamera(); gl.viewport(0, 0, canvas.width, canvas.height);
      gl.clearColor(0.018, 0.035, 0.068, 0); gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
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
      const pulses: Vec3[] = [];
      currentScene.edges.forEach((edge, index) => {
        const a = currentScene.nodes[edge.from].point, b = currentScene.nodes[edge.to].point, control = controlPoint(a, b, index);
        const strength = edge.strength == null ? 0.34 : Math.max(0, Math.min(1, edge.strength));
        const alpha = Math.max(0.08, Math.min(0.58, 0.16 + strength * 0.38));
        const tint: [number, number, number, number] = mode === "main" ? [0.32, 0.62, 0.91, alpha] : [0.91, 0.68, 0.31, alpha];
        for (let step = 0; step < 24; step++) {
          appendLine(lines, bezier(a, control, b, step / 24), tint); appendLine(lines, bezier(a, control, b, (step + 1) / 24), tint);
        }
        if (resolving && mode === "main") pulses.push(bezier(a, control, b, (time * 0.00034 + index * 0.071) % 1));
      });
      drawLines(lines);
      currentScene.nodes.forEach(node => {
        const main = node.kind !== "feeder", color: [number, number, number, number] = main ? [0.22, 0.66, 0.98, 0.98] : [0.96, 0.72, 0.29, 0.98];
        const radius = nodeRadius(node); drawSphere(node.point, radius, color);
        gl.depthMask(false); drawSphere(node.point, radius * 1.9, [color[0], color[1], color[2], 0.13]); gl.depthMask(true);
      });
      pulses.forEach(point => drawSphere(point, 0.055, [0.68, 0.86, 1, 0.98]));
      currentScene.nodes.forEach((node, index) => {
        const label = labelRefs.current[index]; if (!label) return;
        const point = project3(node.point, viewProjection, width, height);
        label.style.transform = `translate3d(${point.x}px,${point.y + node.radius + 8}px,0) translate(-50%,-50%)`;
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
        if (index >= 0) selectRef.current?.(index);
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
    if (resolving) { const tick = (now: number) => { draw(now); raf = window.requestAnimationFrame(tick); }; raf = window.requestAnimationFrame(tick); }
    return () => {
      drawRef.current = null;
      observer.disconnect(); if (raf) window.cancelAnimationFrame(raf);
      canvas.removeEventListener("pointerdown", pointerDown); canvas.removeEventListener("pointermove", pointerMove);
      canvas.removeEventListener("pointerup", pointerUp); canvas.removeEventListener("pointercancel", pointerUp);
      canvas.removeEventListener("wheel", wheel);
      gl.deleteBuffer(sphereVertexBuffer); gl.deleteBuffer(sphereIndexBuffer); gl.deleteBuffer(lineBuffer);
      gl.deleteProgram(sphereProgram); gl.deleteProgram(lineProgram);
    };
  }, [mode, resolving]);
  useEffect(() => {
    drawRef.current?.(performance.now());
  }, [renderScene]);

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

export default function MechanicsScreen({ decision, marketState, streamStatus, symbol, instrumentId, market, name, demo = false, demoPrice, historicalReplay = false, replayFrames = [], onBack, onSwitchMode }: Props) {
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
  const lastPrice = replayFrame?.state.last_price ?? marketState?.last_price ?? (demo ? demoPrice : undefined);
  const resolveTimer = useRef<number | null>(null);
  const activeDomain = selectedDomain == null ? null : DOMAINS[selectedDomain];

  useEffect(() => () => { if (resolveTimer.current != null) window.clearTimeout(resolveTimer.current); }, []);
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
        <div className="instrument-mode-switch" role="group" aria-label="Research mode">
          <button type="button" className="active" aria-pressed={true}>Live</button>
          <button type="button" aria-pressed={false} onClick={() => onSwitchMode?.("backtest")}>Backtest</button>
        </div>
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
      <FieldCanvas mode="main" domainIndex={0} resolving={resolving} onSelect={setSelectedDomain} decision={visibleDecision} marketState={historicalReplay ? replayFrame?.state as QoinMarketState | undefined : marketState} replayPositions={historicalReplay ? (replayFrame?.mechanics_3d ?? []) : undefined} />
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
        <FieldCanvas mode="feeder" domainIndex={selectedDomain ?? 0} resolving={false} decision={visibleDecision} marketState={marketState} replayPositions={historicalReplay ? [] : undefined} />
        <footer className="qoin-vector-modal-foot"><span><i className="qoin-vector-key center" /> Mainstream center</span><span><i className="qoin-vector-key feeder" /> Feeder variables</span><strong>6 feeders · 21 edges · no self-loops</strong></footer>
      </section>
    </div> : null}

    {marketOpen ? <div className="qoin-vector-modal-backdrop" role="presentation" onMouseDown={(event) => { if (event.target === event.currentTarget) setMarketOpen(false); }}>
      <section className="qoin-vector-market-modal" role="dialog" aria-modal="true" aria-label="Market data">
        <header className="qoin-vector-modal-header"><div><span>MARKET CONTEXT</span><h2>{name} · {symbol}</h2><p>Existing market chart and broker controls.</p></div><button type="button" onClick={() => setMarketOpen(false)} aria-label="Close market data">×</button></header>
        <TradingChart symbol={symbol} market={market} name={name} />
        {historicalReplay ? <small className="qoin-vector-research-note">Historical replay · broker execution is disabled. This view is read-only.</small> : demo ? <small className="qoin-vector-research-note">Demo instrument · broker execution controls are disabled for mock data.</small> : <LiveTradingPanel symbol={instrumentId || symbol} name={name} assetClass={market} />}
      </section>
    </div> : null}
  </main>;
}
