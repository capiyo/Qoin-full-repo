import { useEffect, useMemo, useRef, useState } from "react";
import { simulateQoinMechanics3D, type QoinVectorDecision, type QoinMarketState } from "@qoin/core";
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

function FieldCanvas({ mode, domainIndex, resolving, onSelect, decision }: {
  mode: "main" | "feeder";
  domainIndex: number;
  resolving: boolean;
  onSelect?: (index: number) => void;
  decision: QoinVectorDecision | null;
}) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const selectRef = useRef(onSelect);
  selectRef.current = onSelect;
  const scene = useMemo(() => makeScene(mode, domainIndex, decision), [mode, domainIndex, decision]);
  const [simulatedPoints, setSimulatedPoints] = useState<Record<number, Vec3> | null>(null);

  // Rust owns motion integration; this component only renders its returned positions.
  useEffect(() => {
    let active = true;
    setSimulatedPoints(null);
    if (!decision || !scene.nodes.length) return () => { active = false; };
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
      // simulation endpoint is unavailable; do not fabricate a result.
    });
    return () => { active = false; };
  }, [decision, scene]);

  const renderScene = useMemo(() => simulatedPoints ? ({
    nodes: scene.nodes.map((node, index) => ({ ...node, point: simulatedPoints[index + 1] ?? node.point })),
    edges: scene.edges,
  }) : scene, [scene, simulatedPoints]);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;
    let width = 0, height = 0, dpr = 1, yaw = -0.48, pitch = 0.28, zoom = 1, raf = 0;
    let drag: { x: number; y: number; lastX: number; lastY: number; moved: boolean } | null = null;
    const project = (point: Vec3) => {
      const cy = Math.cos(yaw), sy = Math.sin(yaw), cx = Math.cos(pitch), sx = Math.sin(pitch);
      const x = point[0] * cy - point[2] * sy;
      const z1 = point[0] * sy + point[2] * cy;
      const y = point[1] * cx - z1 * sx;
      const z = point[1] * sx + z1 * cx;
      const perspective = 5.9 / (5.9 + z);
      const unit = Math.min(width, height) * 0.205 * zoom;
      return { x: width / 2 + x * unit * perspective, y: height / 2 - y * unit * perspective, z, perspective };
    };
    const curveControl = (a: Vec3, b: Vec3, index: number): Vec3 => {
      const direction = normalize([b[0] - a[0], b[1] - a[1], b[2] - a[2]]);
      let normal = normalize(cross(direction, [0.23, 1, 0.31]));
      if (!Number.isFinite(normal[0]) || Math.hypot(...normal) < 0.1) normal = normalize(cross(direction, [1, 0, 0]));
      const outward = normalize(midpoint(a, b));
      const bend = mode === "main" ? 0.42 : 0.52;
      const sign = index % 2 ? -1 : 1;
      return add(midpoint(a, b), add(scale3(normal, bend * sign), scale3(outward, 0.12)));
    };
    const bezier = (a: Vec3, c: Vec3, b: Vec3, t: number): Vec3 => {
      const u = 1 - t;
      return add(add(scale3(a, u * u), scale3(c, 2 * u * t)), scale3(b, t * t));
    };
    const arrowHead = (from: Vec3, control: Vec3, to: Vec3, t: number, direction: 1 | -1, alpha: number) => {
      const at = project(bezier(from, control, to, t));
      const before = project(bezier(from, control, to, Math.max(0, Math.min(1, t - direction * 0.018))));
      const angle = Math.atan2(at.y - before.y, at.x - before.x);
      const size = 5.5;
      ctx!.save(); ctx!.globalAlpha = alpha; ctx!.fillStyle = "rgba(113,181,255,.8)";
      ctx!.beginPath(); ctx!.moveTo(at.x, at.y);
      ctx!.lineTo(at.x - Math.cos(angle - 0.48) * size, at.y - Math.sin(angle - 0.48) * size);
      ctx!.lineTo(at.x - Math.cos(angle + 0.48) * size, at.y - Math.sin(angle + 0.48) * size);
      ctx!.closePath(); ctx!.fill(); ctx!.restore();
    };
    const draw = (time: number) => {
      if (!width || !height) return;
      ctx!.clearRect(0, 0, width, height);
      const background = ctx!.createRadialGradient(width * 0.5, height * 0.46, 8, width * 0.5, height * 0.46, Math.max(width, height) * 0.68);
      background.addColorStop(0, "rgba(34,91,160,.19)"); background.addColorStop(1, "rgba(4,9,20,0)");
      ctx!.fillStyle = background; ctx!.fillRect(0, 0, width, height);
      // Reference shell: three orthogonal projected great-circle guides.
      ctx!.save(); ctx!.strokeStyle = "rgba(91,157,226,.11)"; ctx!.lineWidth = 1;
      ctx!.beginPath(); ctx!.ellipse(width / 2, height / 2, Math.min(width, height) * 0.35, Math.min(width, height) * 0.19, -0.24, 0, Math.PI * 2); ctx!.stroke();
      ctx!.beginPath(); ctx!.ellipse(width / 2, height / 2, Math.min(width, height) * 0.23, Math.min(width, height) * 0.35, 0.36, 0, Math.PI * 2); ctx!.stroke();
      ctx!.restore();
      const projected = renderScene.nodes.map((node) => project(node.point));
      renderScene.edges.forEach((edge, index) => {
        const a = renderScene.nodes[edge.from].point, b = renderScene.nodes[edge.to].point, control = curveControl(a, b, index);
        const p = project(a), q = project(b), c = project(control);
        const depth = (p.z + q.z + c.z) / 3;
        const alpha = Math.max(0.035, Math.min(0.42, (0.24 - depth * 0.035) * (edge.strength == null ? 0.72 : 0.35 + edge.strength * 1.25)));
        ctx!.beginPath();
        for (let step = 0; step <= 24; step++) {
          const pt = project(bezier(a, control, b, step / 24));
          if (step === 0) ctx!.moveTo(pt.x, pt.y); else ctx!.lineTo(pt.x, pt.y);
        }
        ctx!.strokeStyle = mode === "main" ? `rgba(81,157,237,${alpha})` : `rgba(232,173,80,${alpha + 0.08})`;
        ctx!.lineWidth = mode === "main" ? 1.15 : 1.0; ctx!.lineCap = "round"; ctx!.stroke();
        if (mode === "main") {
          arrowHead(a, control, b, 0.84, 1, alpha + 0.1);
          arrowHead(a, control, b, 0.16, -1, alpha + 0.1);
        }
        if (resolving) {
          const t = (time * 0.00034 + index * 0.071) % 1;
          const pulse = project(bezier(a, control, b, t));
          ctx!.beginPath(); ctx!.arc(pulse.x, pulse.y, 2.1, 0, Math.PI * 2);
          ctx!.fillStyle = mode === "main" ? "rgba(163,214,255,.95)" : "rgba(255,208,122,.9)"; ctx!.fill();
        }
      });
      if (mode === "main") {
        // The seventh pointer for each mainstream vector is its self-interaction loop.
        renderScene.nodes.forEach((node, index) => {
          const p = projected[index], radius = node.radius * Math.max(0.68, p.perspective) * 1.72;
          ctx!.save(); ctx!.strokeStyle = "rgba(89,171,246,.42)"; ctx!.lineWidth = 1.05;
          ctx!.beginPath(); ctx!.ellipse(p.x, p.y, radius, radius * 0.72, -0.48, 0.22, Math.PI * 1.82); ctx!.stroke();
          const angle = -0.48 + Math.PI * 1.82;
          const ax = p.x + Math.cos(angle) * radius, ay = p.y + Math.sin(angle) * radius * 0.72;
          ctx!.fillStyle = "rgba(145,204,255,.82)"; ctx!.beginPath(); ctx!.moveTo(ax, ay);
          ctx!.lineTo(ax - 5, ay - 2.5); ctx!.lineTo(ax - 1.5, ay + 4.5); ctx!.closePath(); ctx!.fill(); ctx!.restore();
        });
      }
      renderScene.nodes.map((node, index) => ({ node, p: projected[index] })).sort((a, b) => a.p.z - b.p.z).forEach(({ node, p }) => {
        const depthScale = Math.max(0.62, Math.min(1.12, p.perspective));
        const radius = node.radius * depthScale;
        const rgb = node.kind === "feeder" ? "245,184,75" : "56,168,248";
        const halo = ctx!.createRadialGradient(p.x, p.y, 1, p.x, p.y, radius * 3.1);
        halo.addColorStop(0, `rgba(${rgb},.32)`); halo.addColorStop(1, `rgba(${rgb},0)`);
        ctx!.fillStyle = halo; ctx!.beginPath(); ctx!.arc(p.x, p.y, radius * 3.1, 0, Math.PI * 2); ctx!.fill();
        ctx!.beginPath(); ctx!.arc(p.x, p.y, radius, 0, Math.PI * 2);
        ctx!.fillStyle = `rgba(${rgb},${0.9 * depthScale})`; ctx!.fill();
        ctx!.strokeStyle = `rgba(219,239,255,${0.72 * depthScale})`; ctx!.lineWidth = 1.1; ctx!.stroke();
        const label = node.label.length > 25 ? node.label.slice(0, 23) + "…" : node.label;
        ctx!.font = `${node.kind === "main" || node.kind === "center" ? "700 12px" : "600 10px"} Inter, "DM Sans", system-ui, sans-serif`;
        ctx!.textAlign = "center"; ctx!.textBaseline = "middle"; ctx!.fillStyle = `rgba(234,243,255,${Math.max(0.58, depthScale)})`;
        ctx!.fillText(label, p.x, p.y + radius + (node.kind === "main" ? 15 : 13), 178);
      });
      ctx!.font = "700 9px Inter, system-ui"; ctx!.textAlign = "left"; ctx!.fillStyle = "rgba(130,165,207,.62)";
      ctx!.fillText(mode === "main" ? "SHARED 3D VECTOR FIELD · 7 DOMAINS" : "3D FEEDER FIELD · COMPLETE K7", 14, 19);
    };
    const resize = () => {
      const rect = canvas.getBoundingClientRect(); width = rect.width; height = rect.height; dpr = Math.min(2, window.devicePixelRatio || 1);
      if (!width || !height) return;
      canvas.width = Math.round(width * dpr); canvas.height = Math.round(height * dpr); ctx!.setTransform(dpr, 0, 0, dpr, 0, 0); draw(performance.now());
    };
    const hitTest = (x: number, y: number) => {
      let best = -1, distance = 34;
      renderScene.nodes.forEach((node, index) => { const p = project(node.point); const d = Math.hypot(p.x - x, p.y - y); if (d < distance) { distance = d; best = index; } });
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
        const rect = canvas.getBoundingClientRect(); const index = hitTest(event.clientX - rect.left, event.clientY - rect.top);
        if (index >= 0) selectRef.current?.(index);
      }
      drag = null;
    };
    const wheel = (event: WheelEvent) => { event.preventDefault(); zoom = Math.max(0.72, Math.min(1.5, zoom * (event.deltaY > 0 ? 0.94 : 1.06))); draw(performance.now()); };
    canvas.addEventListener("pointerdown", pointerDown); canvas.addEventListener("pointermove", pointerMove); canvas.addEventListener("pointerup", pointerUp);
    canvas.addEventListener("pointercancel", pointerUp); canvas.addEventListener("wheel", wheel, { passive: false });
    const observer = new ResizeObserver(resize); observer.observe(canvas); resize();
    if (resolving) { const tick = (now: number) => { draw(now); raf = window.requestAnimationFrame(tick); }; raf = window.requestAnimationFrame(tick); }
    return () => { observer.disconnect(); if (raf) window.cancelAnimationFrame(raf); canvas.removeEventListener("pointerdown", pointerDown); canvas.removeEventListener("pointermove", pointerMove); canvas.removeEventListener("pointerup", pointerUp); canvas.removeEventListener("pointercancel", pointerUp); canvas.removeEventListener("wheel", wheel); };
  }, [renderScene, mode, resolving]);
  return <canvas ref={canvasRef} className="qoin-vector-field-canvas" aria-label={mode === "main" ? "Seven mainstream vectors in a fully interconnected three-dimensional field. Select a node to inspect its feeders." : "Selected mainstream vector and six all-to-all connected feeder variables in three dimensions."} />;
}

function terminalOutcome(decision: QoinVectorDecision | null): "BUY" | "SELL" | null {
  if (!decision) return null;
  const action = String(decision.decision ?? decision.action ?? "").toUpperCase();
  return action === "BUY" || action === "SELL" ? action : null;
}

export default function MechanicsScreen({ decision, marketState, streamStatus, symbol, instrumentId, market, name, demo = false, historicalReplay = false, onBack }: Props) {
  const [selectedDomain, setSelectedDomain] = useState<number | null>(null);
  const [marketOpen, setMarketOpen] = useState(false);
  const [resolving, setResolving] = useState(false);
  const [resolved, setResolved] = useState(false);
  const result = terminalOutcome(decision);
  const lastPrice = marketState?.last_price;
  const resolveTimer = useRef<number | null>(null);
  const activeDomain = selectedDomain == null ? null : DOMAINS[selectedDomain];

  useEffect(() => () => { if (resolveTimer.current != null) window.clearTimeout(resolveTimer.current); }, []);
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

    <section className={"qoin-vector-field-stage" + (resolving ? " is-resolving" : "")}>
      <div className="qoin-vector-stage-heading"><div><span>MAINSTREAM FIELD</span><h1>Seven interconnected vectors</h1><p>Drag to orbit · scroll to zoom · select any blue node to open its feeder field.</p></div><small>3D VECTOR SPACE · SPATIAL RESOLUTION</small></div>
      <FieldCanvas mode="main" domainIndex={0} resolving={resolving} onSelect={setSelectedDomain} decision={decision} />
      <div className="qoin-vector-stage-foot"><span><i className="qoin-vector-key main" /> Mainstream vector</span><span>49 pointers · 42 cross-vector + 7 self-interactions</span><span>{historicalReplay ? "Replay geometry inputs unavailable · no synthetic weights" : "Engine-weighted geometry · no local outcomes"}</span></div>
    </section>

    <section className="qoin-vector-terminal" aria-live="polite">
      <div className="qoin-vector-terminal-copy"><span>3D SPATIAL FUNCTION</span><strong>{resolved && result ? "Engine field resolved" : resolving ? "Resolving spatial field…" : "Terminal resolution"}</strong><small>{historicalReplay ? "Historical engine output from the selected replay. Only values returned by the replay are shown; unavailable geometry inputs are not reconstructed." : resolved ? "Terminal outcome returned by the Qoin engine decision. The 3D geometry is shaped by engine attended features and attention weights." : "The live engine decision drives the spatial field. BUY / SELL appears only at the terminal output."}</small></div>
      <div className="qoin-vector-terminal-action">
        {resolved && result ? <div className={"qoin-vector-outcome " + result.toLowerCase()}>{result}</div> : <button type="button" onClick={runResolve} disabled={!result || resolving}>{resolving ? "Resolving…" : "Run 3D resolve"}</button>}
      </div>
      {resolving ? <div className="qoin-vector-progress-track"><i /></div> : null}
      {!result ? <small className="qoin-vector-no-result">Waiting for a valid engine decision; no terminal output is fabricated.</small> : null}
      {resolved ? <small className="qoin-vector-research-note">{"Qoin engine decision · no order submitted · score " + (decision?.score?.toFixed(5) ?? "—")}</small> : null}
    </section>

    {historicalReplay && decision?.feature_trace?.length ? <section className="qoin-replay-feature-trace" aria-label="Historical replay engine trace">
      <header><strong>Historical engine trace</strong><span>{decision.input_event?.event_type ?? "Replay decision"} · {decision.input_event?.event_id ?? "source event not returned"}</span></header>
      <div className="trace-table-wrap"><table className="trace-table"><thead><tr><th>Feature</th><th>Raw input</th><th>Normalized</th><th>Directional contribution</th></tr></thead>
        <tbody>{decision.feature_trace.map(item=><tr key={item.name}><td>{item.name.replaceAll("_"," ")}</td><td>{item.raw_value.toPrecision(5)}</td><td>{item.normalized_value.toFixed(5)}</td><td>{item.directional_contribution == null ? "—" : item.directional_contribution.toFixed(5)}</td></tr>)}</tbody></table></div>
    </section> : null}

    {activeDomain ? <div className="qoin-vector-modal-backdrop" role="presentation" onMouseDown={(event) => { if (event.target === event.currentTarget) setSelectedDomain(null); }}>
      <section className="qoin-vector-modal" role="dialog" aria-modal="true" aria-label={activeDomain.name + " feeder field"}>
        <header className="qoin-vector-modal-header"><div><span>FEEDER GEOMETRY · SPACING 3</span><h2>{activeDomain.name}</h2><p>Center vector plus six feeder variables · every feeder connects to the center and all other feeders.</p></div><button type="button" onClick={() => setSelectedDomain(null)} aria-label="Close feeder modal">×</button></header>
        <FieldCanvas mode="feeder" domainIndex={selectedDomain ?? 0} resolving={false} decision={decision} />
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
