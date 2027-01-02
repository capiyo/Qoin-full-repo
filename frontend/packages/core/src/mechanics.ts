import type { QoinMarketMechanicsDecision, QoinMarketProfile, QoinVectorDecision } from "./qoinApi";

export const QOIN_MECHANICS_WIRE_VISIBILITY_CUTOFF = 0.18;
export const QOIN_MECHANICS_MOTION_DURATION_MS = 180;
export const QOIN_MECHANICS_VECTOR_HIT_RADIUS = 0.055;
export const QOIN_MECHANICS_RING_RADIUS_X = 0.36;
export const QOIN_MECHANICS_RING_RADIUS_Y = 0.26;
export const QOIN_MECHANICS_RING_CENTER_Y = 0.39;
export const QOIN_MECHANICS_INNER_RING_SCALE = 0.56;
export const QOIN_MECHANICS_RING_CAPACITY = 14;

export type MechanicsPoint = { x: number; y: number };
export type MechanicsVector = {
  name: string;
  rawValue: number | null;
  normalizedValue: number | null;
  clampedValue: number | null;
  scale: number | null;
  direction: number | null;
  magnitude: number | null;
  weight: number | null;
  spacing: number | null;
  hierarchyNormalizedValue?: number | null;
  hierarchyDirectionalValue?: number | null;
  hierarchyCoverage?: number;
  origin: MechanicsPoint;
  end: MechanicsPoint;
};
export type MechanicsWire = { from: string; to: string; weight: number };
export type MechanicsFrame = { vectors: MechanicsVector[]; wires: MechanicsWire[] };
export type MechanicsSelection = { selectedId: string | null; modalOpen: boolean };
export type MechanicsMotionState = {
  from: MechanicsFrame | null;
  to: MechanicsFrame | null;
  startedAt: number;
  duration: number;
  stale: boolean;
  signature: string;
};

type AdaptiveRelationship = {
  source?: string;
  target?: string;
  weight?: number;
  contemporaneous_association_mean?: number;
  source_leads_target_lagged_association_mean?: number;
  target_leads_source_lagged_association_mean?: number;
};
type AdaptivePayload = {
  status?: string;
  mode?: string;
  live_score?: number;
  learned_score?: number;
  composition?: {
    live_weight?: number;
    learned_weight?: number;
    live_component?: number;
    learned_component?: number;
    candidate_composed_score?: number;
    effective_score?: number;
    learned_influence_enabled?: boolean;
    mode?: string;
    [key: string]: unknown;
  };
  variable_weights?: Record<string, number>;
  variable_positions?: Record<string, MechanicsPoint>;
  matrix?: AdaptiveRelationship[];
};
type MechanicsDecision = QoinVectorDecision & {
  feature_names?: string[];
  feature_values?: Array<number | null>;
  availability?: boolean[];
  attention?: number[][];
  learned_relationships?: number[][];
  attended_features?: number[];
  directional_contributions?: number[];
  action?: string;
  variable_positions?: Record<string, MechanicsPoint>;
  adaptive_v2?: AdaptivePayload;
  market_mechanics?: QoinMarketMechanicsDecision | null;
  vector_state?: {
    variables?: Array<{
      name?: string;
      value?: number | null;
      available?: boolean | null;
      attended_value?: number | null;
      directional_contribution?: number | null;
    }>;
    attention?: number[][];
    learned_relationships?: number[][];
    [key: string]: unknown;
  } | null;
  interaction_state?: {
    attention?: number[][];
    learned_relationships?: number[][];
    [key: string]: unknown;
  } | null;
};

const finite = (value: unknown): value is number => typeof value === "number" && Number.isFinite(value);
const unique = (values: string[]) => [...new Set(values.filter((value) => typeof value === "string" && value.length > 0))];

function hasAdaptiveVector(decision: MechanicsDecision): boolean {
  const names = decision.feature_names;
  const attention = decision.attention;
  const learned = decision.learned_relationships;
  if (!names?.length || !attention || !learned) return false;
  const count = names.length;
  return attention.length === count
    && attention.every((row) => row.length === count)
    && learned.length === count
    && learned.every((row) => row.length === count);
}

function hierarchySnapshot(decision: MechanicsDecision) {
  const root = decision.hierarchy?.normalized_snapshot;
  if (root && (root.mainstreams?.length || root.feeders?.length)) return root;
  const accountSnapshots = Object.values(decision.account_adaptive_decisions ?? {})
    .map(item => item.hierarchy?.normalized_snapshot)
    .filter((item): item is NonNullable<typeof item> => !!item && (item.mainstreams?.length ?? 0) > 0)
    .sort((a, b) => (b.event_time_ms ?? 0) - (a.event_time_ms ?? 0));
  return accountSnapshots[0];
}

function payloadNames(decision: MechanicsDecision, marketProfile?: QoinMarketProfile): string[] {
  // Provider-discovered schema and persisted hierarchy dimensions are authoritative.
  if (hasAdaptiveVector(decision)) return unique(decision.feature_names ?? []);
  if (decision.market_mechanics?.feature_names?.length
    && (!marketProfile || decision.market_mechanics.profile === marketProfile)) {
    return unique(decision.market_mechanics.feature_names);
  }
  const hierarchyNames = hierarchySnapshot(decision)?.mainstreams?.map(item => item.key) ?? [];
  const traceNames = decision.feature_trace?.map((item) => item.name) ?? [];
  const matrixNames = (decision.adaptive_v2?.matrix ?? []).flatMap((item) => [item.source ?? "", item.target ?? ""]);
  return unique([
    ...(decision.feature_names ?? []),
    ...hierarchyNames,
    ...traceNames,
    ...Object.keys(decision.features ?? {}),
    ...Object.keys(decision.raw_inputs ?? {}),
    ...Object.keys(decision.adaptive_v2?.variable_weights ?? {}),
    ...matrixNames,
  ]);
}

function deterministicPositions(names: string[]): Map<string, MechanicsPoint> {
  const ordered = [...names].sort();
  const result = new Map<string, MechanicsPoint>();
  // Fallback geometry fills the whole canvas: variables sit on an ellipse
  // around the centre (large sets alternate onto a second inner ring), so the
  // vector space uses the full width and height on every screen shape. The
  // engine's supplied learned positions still take precedence.
  const count = ordered.length;
  const twoRings = count > QOIN_MECHANICS_RING_CAPACITY;
  const round = (value: number) => Math.round(value * 1000) / 1000;
  ordered.forEach((name, index) => {
    const inner = twoRings && index % 2 === 1;
    const ringSize = twoRings ? Math.ceil(count / 2) : count;
    const ringIndex = twoRings ? Math.floor(index / 2) : index;
    const angle = -Math.PI / 2 + (ringIndex / Math.max(1, ringSize)) * Math.PI * 2 + (inner ? Math.PI / Math.max(1, ringSize) : 0);
    const scale = inner ? QOIN_MECHANICS_INNER_RING_SCALE : 1;
    result.set(name, {
      x: round(0.5 + Math.cos(angle) * QOIN_MECHANICS_RING_RADIUS_X * scale),
      y: round(QOIN_MECHANICS_RING_CENTER_Y + Math.sin(angle) * QOIN_MECHANICS_RING_RADIUS_Y * scale),
    });
  });
  return result;
}

/** Display measurement for a variable: its absolute attended value capped to the range 0..1. Direction is shown separately. */
export function mechanicsMeasure(value: number | null | undefined): number | null {
  return typeof value === "number" && Number.isFinite(value) ? Math.min(1, Math.max(0, Math.abs(value))) : null;
}
export function formatMechanicsMeasure(measure: number | null | undefined): string {
  return typeof measure === "number" && Number.isFinite(measure) ? Math.min(1, Math.max(0, measure)).toFixed(2) : "–";
}

export function buildMechanicsFrame(input: QoinVectorDecision | null, marketProfile?: QoinMarketProfile): MechanicsFrame {
  if (!input) return { vectors: [], wires: [] };
  const decision = (input ?? {}) as MechanicsDecision;
  const engineVariables = decision.vector_state?.variables?.filter(
    (item): item is NonNullable<typeof item> & { name: string } =>
      typeof item.name === "string" && item.name.length > 0
  ) ?? [];
  const engineVariableMap = new Map(engineVariables.map(item => [item.name, item]));
  const engineNames = unique(engineVariables.map(item => item.name));
  const engineState = engineNames.length > 0;
  const engineAttention = decision.vector_state?.attention
    ?? decision.interaction_state?.attention;
  const engineLearned = decision.vector_state?.learned_relationships
    ?? decision.interaction_state?.learned_relationships;
  const adaptive = hasAdaptiveVector(decision);
  const profile = !adaptive && !engineState && decision.market_mechanics?.feature_names?.length === 7
    && (!marketProfile || decision.market_mechanics.profile === marketProfile)
    ? decision.market_mechanics : null;
  const names = engineState ? engineNames : adaptive ? unique(decision.feature_names ?? [])
    : profile ? unique(profile.feature_names)
    : payloadNames(decision, marketProfile);
  const fallbackPositions = deterministicPositions(names);
  const featureTrace = profile || adaptive ? [] : decision.feature_trace ?? [];
  const traces = new Map(featureTrace.map((item) => [item.name, item]));
  const vectors = names.map((name): MechanicsVector => {
    const trace = traces.get(name);
    const traceRaw = trace?.raw_value;
    const featureRaw = profile || adaptive ? undefined : decision.features?.[name];
    const inputRaw = profile || adaptive ? undefined : decision.raw_inputs?.[name];
    const traceNormalized = trace?.normalized_value;
    const traceClamped = trace?.clamped_value;
    const canonicalIndex = profile
      ? profile.feature_names.indexOf(name)
      : adaptive ? (decision.feature_names ?? []).indexOf(name)
      : Array.isArray(decision.feature_names) ? decision.feature_names.indexOf(name) : -1;
    const engineVariable = engineVariableMap.get(name);
    const attendedValue = finite(engineVariable?.attended_value) ? engineVariable.attended_value
      : canonicalIndex >= 0
        ? (profile ? profile.attended_features?.[canonicalIndex] : decision.attended_features?.[canonicalIndex])
        : undefined;
    const traceContribution = finite(engineVariable?.directional_contribution) ? engineVariable.directional_contribution
      : profile
        ? profile.directional_contributions?.[canonicalIndex]
        : adaptive ? decision.directional_contributions?.[canonicalIndex]
        : trace?.directional_contribution;
    const adaptiveRaw = adaptive && canonicalIndex >= 0 ? decision.feature_values?.[canonicalIndex] : undefined;
    const engineAvailable = engineVariable?.available !== false;
    const raw = engineState ? (engineAvailable && finite(engineVariable?.value) ? engineVariable.value : null)
      : profile ? null : finite(adaptiveRaw) ? adaptiveRaw : finite(traceRaw) ? traceRaw : finite(featureRaw) ? featureRaw : finite(inputRaw) ? inputRaw : null;
    const normalized = finite(attendedValue) ? attendedValue
      : engineState && engineAvailable && finite(engineVariable?.value) && Math.abs(engineVariable.value) <= 1
        ? engineVariable.value
        : finite(traceNormalized) ? traceNormalized
        : finite(traceClamped) ? traceClamped : null;
    const clamped = profile || adaptive ? null : finite(traceClamped) ? traceClamped : null;
    const contribution = finite(traceContribution) ? traceContribution : null;
    const magnitude = normalized == null ? (contribution == null ? null : Math.abs(contribution)) : Math.abs(normalized);
    // Mechanics presentation is a vertical flow: all feature vectors start
    // at the top and progress downward. Engine positions remain data, not layout.
    const origin = fallbackPositions.get(name)!;
    const dx = origin.x - 0.5;
    const dy = origin.y - 0.5;
    const baseDirection = Math.atan2(dy, dx);
    const signedValue = normalized ?? contribution;
    const direction = signedValue == null ? null : (signedValue < 0 ? baseDirection + Math.PI : baseDirection);
    const length = magnitude == null ? 0 : magnitude * 0.18;
    const end = direction == null ? origin : { x: origin.x + Math.cos(direction) * length, y: origin.y + Math.sin(direction) * length };
    const adaptiveWeight = profile || adaptive ? undefined : decision.adaptive_v2?.variable_weights?.[name];
    const traceWeight = profile || adaptive ? undefined : trace?.directional_weight;
    const weight = finite(adaptiveWeight) ? adaptiveWeight : finite(traceWeight) ? traceWeight : null;
    const traceScale = trace?.scale;
    const traceSpacing = trace?.spacing;
    return {
      name, rawValue: raw, normalizedValue: normalized, clampedValue: clamped,
      scale: finite(traceScale) ? traceScale : null, direction, magnitude, weight,
      spacing: finite(traceSpacing) ? traceSpacing : null,
      origin, end,
    };
  });
  const vectorNames = new Set(names);
  const wires: MechanicsWire[] = [];
  const matrix = profile?.attention ?? (engineState ? engineAttention : decision.attention);
  // Attention rows/columns use the market profile's canonical seven-variable
  // order when available; otherwise use the legacy vector trace order.
  const traceNames = featureTrace.map((item) => item.name);
  const matrixNames: string[] = profile
    ? profile.feature_names
    : engineState ? engineNames
    : adaptive ? (decision.feature_names ?? [])
    : decision.feature_names && decision.feature_names.length === matrix?.length
      ? decision.feature_names
      : (traceNames.length === matrix?.length ? traceNames : []);
  if (Array.isArray(matrix)) {
    matrix.forEach((row, fromIndex) => row.forEach((weight, toIndex) => {
      const from = matrixNames[fromIndex];
      const to = matrixNames[toIndex];
      if (from && to && vectorNames.has(from) && vectorNames.has(to) && finite(weight)) {
        wires.push({ from, to, weight });
      }
    }));
  }
  const addAdaptiveWire = (from: string | undefined, to: string | undefined, weight: unknown) => {
    if (!from || !to || !vectorNames.has(from) || !vectorNames.has(to) || !finite(weight)) return;
    const existing = wires.findIndex((wire) => wire.from === from && wire.to === to);
    if (existing >= 0) {
      wires[existing] = { ...wires[existing], weight };
      return;
    }
    wires.push({ from, to, weight });
  };
  for (const relation of (profile || adaptive || engineState ? [] : (decision.adaptive_v2?.matrix ?? []))) {
    const aggregate = finite(relation.weight) ? relation.weight
      : finite(relation.contemporaneous_association_mean) ? relation.contemporaneous_association_mean : null;
    if (aggregate != null) {
      addAdaptiveWire(relation.source, relation.target, aggregate);
      continue;
    }
    // Directional lagged associations are separate payload entries: never mirror or infer them.
    addAdaptiveWire(relation.source, relation.target, relation.source_leads_target_lagged_association_mean);
    addAdaptiveWire(relation.target, relation.source, relation.target_leads_source_lagged_association_mean);
  }
  wires.sort((a, b) => Math.abs(b.weight) - Math.abs(a.weight) || (a.from < b.from ? -1 : a.from > b.from ? 1 : 0) || (a.to < b.to ? -1 : a.to > b.to ? 1 : 0));
  return { vectors, wires };
}

export function findMechanicsVectorAtPoint(frame: MechanicsFrame, point: MechanicsPoint): string | null {
  let nearestName: string | null = null;
  let nearestDistance = QOIN_MECHANICS_VECTOR_HIT_RADIUS;
  for (const vector of frame.vectors) {
    const distance = Math.hypot(vector.origin.x - point.x, vector.origin.y - point.y);
    if (distance <= nearestDistance) {
      nearestDistance = distance;
      nearestName = vector.name;
    }
  }
  return nearestName;
}

export function createMechanicsSelection(): MechanicsSelection {
  return { selectedId: null, modalOpen: false };
}
export function selectMechanicsVector(_state: MechanicsSelection, name: string): MechanicsSelection {
  return { selectedId: name, modalOpen: true };
}
export function selectMechanicsDecision(): MechanicsSelection {
  return { selectedId: null, modalOpen: true };
}
export function dismissMechanicsSelection(): MechanicsSelection {
  return createMechanicsSelection();
}

export function createMechanicsMotionState(): MechanicsMotionState {
  return { from: null, to: null, startedAt: 0, duration: 0, stale: false, signature: "" };
}

function easeOutCubic(value: number): number {
  return 1 - Math.pow(1 - value, 3);
}

function interpolateNumber(from: number, to: number, amount: number): number {
  return from + (to - from) * amount;
}

export function interpolateMechanicsFrame(from: MechanicsFrame, to: MechanicsFrame, amount: number): MechanicsFrame {
  const progress = Math.max(0, Math.min(1, amount));
  if (progress >= 1) return to;
  if (progress <= 0) return from;
  const t = easeOutCubic(progress);
  const previous = new Map(from.vectors.map((vector) => [vector.name, vector]));
  const vectors = to.vectors.map((target) => {
    const source = previous.get(target.name);
    if (!source) return target;
    const mix = (a: number | null, b: number | null) => a == null || b == null ? b : interpolateNumber(a, b, t);
    return {
      ...target,
      magnitude: mix(source.magnitude, target.magnitude),
      weight: mix(source.weight, target.weight),
      origin: { x: interpolateNumber(source.origin.x, target.origin.x, t), y: interpolateNumber(source.origin.y, target.origin.y, t) },
      end: { x: interpolateNumber(source.end.x, target.end.x, t), y: interpolateNumber(source.end.y, target.end.y, t) },
    };
  });
  const previousWires = new Map(from.wires.map((wire) => [wire.from + "\u0000" + wire.to, wire]));
  const wires = to.wires.map((target) => {
    const source = previousWires.get(target.from + "\u0000" + target.to);
    return source ? { ...target, weight: interpolateNumber(source.weight, target.weight, t) } : target;
  });
  return { vectors, wires };
}

export function updateMechanicsMotion(
  state: MechanicsMotionState,
  frame: MechanicsFrame,
  now: number,
  duration = QOIN_MECHANICS_MOTION_DURATION_MS,
): MechanicsMotionState {
  const signature = JSON.stringify(frame);
  if (state.stale) return state;
  if (signature === state.signature) {
    if (duration === 0 && state.duration > 0 && state.to) {
      return { ...state, from: state.to, duration: 0, startedAt: now };
    }
    return state;
  }
  const current = state.to && state.from
    ? getMechanicsMotionFrame(state, now)
    : null;
  return {
    from: current ?? frame,
    to: frame,
    startedAt: now,
    duration: current ? Math.max(0, duration) : 0,
    stale: false,
    signature,
  };
}

export function markMechanicsStale(state: MechanicsMotionState, now: number): MechanicsMotionState {
  if (state.stale) return state;
  const frozen = getMechanicsMotionFrame(state, now);
  return { ...state, from: frozen, to: frozen, duration: 0, startedAt: now, stale: true };
}

export function resumeMechanicsMotion(state: MechanicsMotionState): MechanicsMotionState {
  return { ...state, stale: false };
}

export function mechanicsMotionIsActive(state: MechanicsMotionState, now: number): boolean {
  return !state.stale && state.from !== null && state.to !== null && state.duration > 0
    && now < state.startedAt + state.duration;
}

export function getMechanicsMotionFrame(state: MechanicsMotionState, now: number): MechanicsFrame {
  if (!state.to) return { vectors: [], wires: [] };
  if (state.stale || !state.from || state.duration <= 0) return state.to;
  const progress = Math.max(0, Math.min(1, (now - state.startedAt) / state.duration));
  return interpolateMechanicsFrame(state.from, state.to, progress);
}
