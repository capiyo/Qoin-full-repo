import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import {
  buildMechanicsFrame, formatMechanicsMeasure, mechanicsMeasure, createMechanicsMotionState, createMechanicsSelection, findMechanicsVectorAtPoint, QOIN_MECHANICS_WIRE_VISIBILITY_CUTOFF,
  dismissMechanicsSelection, getMechanicsMotionFrame, markMechanicsStale,
  resumeMechanicsMotion, selectMechanicsDecision, selectMechanicsVector,
  updateMechanicsMotion,
} from "../src/mechanics.ts";

const payload = (count) => {
  const names = Array.from({ length: count }, (_, index) => "variable_" + index);
  return {
    symbol: "TEST",
    feature_names: names,
    features: Object.fromEntries(names.map((name, index) => [name, index + 1])),
    feature_trace: names.map((name, index) => ({
      name, raw_value: index + 1, transform: "identity", scale: 1,
      normalized_value: (index + 1) / count, clamped_value: (index + 1) / count,
      bullish_weight: 1, bearish_weight: 1, bullish_weighted_term: 1, bearish_weighted_term: 1,
      directional_weight: 0.5, directional_contribution: (index + 1) / count,
    })),
    attention: names.map((_, row) => names.map((__, column) => row === column ? 0 : (row + column + 1) / (count * 2))),
  };
};

test("market selection builds the native Mechanics scene before a decision exists", () => {
  for (const profile of ["forex", "stocks", "derivatives"]) {
    const frame = buildMechanicsFrame(null, profile);
    assert.equal(frame.vectors.length, 7, profile + " must render its seven market forces");
    assert.ok(frame.vectors.every(vector => vector.rawValue === null && vector.normalizedValue === null));
    assert.equal(frame.wires.length, 0, "unobserved relationships must not be fabricated");
  }
});

test("native Mechanics receives the selected instrument market even while Archive is active", () => {
  const screen = readFileSync(new URL("../../../apps/mobile/src/screens/ArchiveExploreScreen.tsx", import.meta.url), "utf8");
  const mobile = readFileSync(new URL("../../../apps/mobile/src/components/MobileMechanicsScreen.tsx", import.meta.url), "utf8");
  assert.match(screen, /marketProfile=\{selected\.market === "FX" \? "forex" : selected\.market === "Equities" \|\| selected\.market === "Indices" \? "stocks" : "derivatives"\}/);
  assert.match(mobile, /marketProfile\?: "forex" \| "stocks" \| "derivatives"/);
  assert.match(mobile, /buildMechanicsFrame\(visibleDecision,mechanicsProfile\)/);
});

test("golden positions are identical for web, mobile and desktop renderers", () => {
  const frame = buildMechanicsFrame(payload(7));
  const golden = [
    ["variable_0", { x: 0.5, y: 0.13 }], ["variable_1", { x: 0.781, y: 0.228 }],
    ["variable_2", { x: 0.851, y: 0.448 }], ["variable_3", { x: 0.656, y: 0.624 }],
    ["variable_4", { x: 0.344, y: 0.624 }], ["variable_5", { x: 0.149, y: 0.448 }],
    ["variable_6", { x: 0.219, y: 0.228 }],
  ];
  assert.deepEqual(frame.vectors.map(({ name, origin }) => [name, origin]), golden);
  assert.deepEqual(frame.vectors.map(({ name, origin }) => [name, origin]), buildMechanicsFrame(payload(7)).vectors.map(({ name, origin }) => [name, origin]));
});

test("web and mobile renderers derive their geometry from the authoritative seven-force decision", () => {
  const web = readFileSync(new URL("../../../apps/web/src/components/MechanicsScreen.tsx", import.meta.url), "utf8");
  const mobile = readFileSync(new URL("../../../apps/mobile/src/components/MobileMechanicsScreen.tsx", import.meta.url), "utf8");
  assert.match(web, /function makeScene/);
  assert.match(web, /decision\?\.attention/);
  assert.match(web, /for \(let from = 0; from < domains\.length; from\+\+\)/);
  assert.match(mobile, /buildMechanicsFrame\(visibleDecision(?:,|\))/);
  assert.match(mobile, /frame\.vectors/);
  assert.match(mobile, /pairWires\.map/);
  for (const source of [web, mobile]) {
    assert.doesNotMatch(source, /QOIN_FEATURE_NAMES|QOIN_FEATURE_SHORT_NAMES/);
  }
});

test("render model supports 7, 20 and 40 payload variables without a fixed count", () => {
  for (const count of [7, 20, 40]) {
    const frame = buildMechanicsFrame(payload(count));
    assert.equal(frame.vectors.length, count);
    assert.ok(frame.vectors.every((vector) => Number.isFinite(vector.origin.x) && Number.isFinite(vector.origin.y)));
  }
});

test("additive adaptive variables extend V1 names without shifting V1 attention coordinates", () => {
  const input = {
    ...payload(7),
    adaptive_v2: {
      mode: "shadow",
      variable_weights: { extra_depth: 0.35, extra_volume: 0.22 },
      matrix: [{ source: "extra_depth", target: "variable_1", contemporaneous_association_mean: 0.72 }],
    },
  };
  const frame = buildMechanicsFrame(input);
  assert.equal(frame.vectors.length, 9);
  assert.deepEqual(frame.vectors.slice(0, 7).map((vector) => vector.name), input.feature_names);
  assert.ok(frame.wires.some((wire) => wire.from === "extra_depth" && wire.to === "variable_1" && wire.weight === 0.72));
});

test("provider-backed adaptive backtest vectors override legacy seven-variable profile dimensions", () => {
  const names = ["order_flow_imbalance", "liquidity_spread", "realized_volatility"];
  const input = {
    ...payload(7),
    action: "buy",
    feature_names: names,
    feature_values: [0.8, 0.4, 0.1],
    availability: [true, true, true],
    attended_features: [1.2, 0.6, 0.15],
    directional_contributions: [0.26, 0.08, 0],
    attention: [[0.6, 0.3, 0.1], [0.2, 0.7, 0.1], [0.15, 0.15, 0.7]],
    learned_relationships: [[1, 0.5, 0.1], [0.5, 1, -0.2], [0.1, -0.2, 1]],
    market_mechanics: {
      profile: "forex",
      feature_names: ["legacy_a", "legacy_b", "legacy_c", "legacy_d", "legacy_e", "legacy_f", "legacy_g"],
      attention: Array.from({ length: 7 }, () => Array(7).fill(1 / 7)),
      attended_features: Array(7).fill(0),
      directional_contributions: Array(7).fill(0),
    },
  };
  const frame = buildMechanicsFrame(input, "forex");
  assert.deepEqual(frame.vectors.map(vector => vector.name), names);
  assert.equal(frame.vectors.length, 3);
  assert.equal(frame.wires.length, 9);
  assert.equal(frame.vectors[0].normalizedValue, 1.2);
  assert.ok(frame.wires.some(wire => wire.from === names[0] && wire.to === names[1] && wire.weight === 0.3));
});

test("seven-force attention exposes all 49 directed links in canonical feature order", () => {
  const input = payload(7);
  input.feature_names = ["force_a", "force_b", "force_c", "force_d", "force_e", "force_f", "force_g"];
  input.feature_trace = input.feature_names.map((name, index) => ({ ...input.feature_trace[index], name }));
  input.features = Object.fromEntries(input.feature_names.map((name, index) => [name, index + 1]));
  input.attention = Array.from({ length: 7 }, (_, row) => Array.from({ length: 7 }, (_, column) => row === column ? 0.01 : 0.001));
  const frame = buildMechanicsFrame(input);
  assert.equal(frame.wires.length, 49);
  assert.ok(frame.wires.some((wire) => wire.from === "force_a" && wire.to === "force_a"));
  assert.ok(frame.wires.some((wire) => wire.from === "force_a" && wire.to === "force_g"));
  assert.ok(frame.wires.some((wire) => wire.from === "force_g" && wire.to === "force_a"));
  assert.ok(frame.wires.every((wire) => Number.isFinite(wire.weight)));
});

test("web and mobile Mechanics render the complete seven-variable peer network without floating pulses", () => {
  const frame = buildMechanicsFrame(payload(7));
  const pairs = new Set(frame.wires.filter(wire => wire.from !== wire.to).map(wire => [wire.from, wire.to].sort().join(":")));
  assert.equal(pairs.size, 21);

  const web = readFileSync(new URL("../../../apps/web/src/components/MechanicsScreen.tsx", import.meta.url), "utf8");
  const mobile = readFileSync(new URL("../../../apps/mobile/src/components/MobileMechanicsScreen.tsx", import.meta.url), "utf8");
  assert.match(web, /for \(let from = 0; from < domains\.length; from\+\+\)/);
  assert.doesNotMatch(web, /pulses\.forEach|requestAnimationFrame\(tick\)/);
  assert.match(web, /Bidirectional flow highlights travel only on real, weighted peer edges/);
  assert.match(web, /edge\.strength/);
  assert.match(web, /requestAnimationFrame\(animate\)/);
  assert.doesNotMatch(web, /drawSphere\(point, 0\.055/);
  assert.match(mobile, /pairWires\.map/);
  assert.match(mobile, /frame\.wires/);
  assert.match(web, /qoin-vector-chart-trigger/);
  assert.match(web, /setChartOpen\(true\)/);
  assert.match(web, /<TradingChart/);
  assert.match(web, /const result = terminalOutcome\(visibleDecision, mechanicsMarket\)/);
  assert.ok((mobile.match(/accessibilityLabel="Open price chart"/g) ?? []).length >= 2);
});

test("adaptive lagged relationships render only the explicitly supplied direction and weight", () => {
  const input = {
    ...payload(2),
    adaptive_v2: {
      matrix: [{
        source: "variable_0",
        target: "variable_1",
        source_leads_target_lagged_association_mean: 0.72,
        target_leads_source_lagged_association_mean: -0.41,
      }],
    },
  };
  const frame = buildMechanicsFrame(input);
  assert.ok(frame.wires.some((wire) => wire.from === "variable_0" && wire.to === "variable_1" && wire.weight === 0.72));
  assert.ok(frame.wires.some((wire) => wire.from === "variable_1" && wire.to === "variable_0" && wire.weight === -0.41));

  input.adaptive_v2.matrix[0].weight = 0.63;
  const aggregate = buildMechanicsFrame(input);
  assert.ok(aggregate.wires.some((wire) => wire.from === "variable_0" && wire.to === "variable_1" && wire.weight === 0.63));
  assert.ok(aggregate.wires.some((wire) => wire.from === "variable_1" && wire.to === "variable_0" && wire.weight === input.attention[1][0]));
  assert.ok(!aggregate.wires.some((wire) => wire.from === "variable_1" && wire.to === "variable_0" && wire.weight === 0.63));
});

test("motion changes only when the frame changes", () => {
  const first = buildMechanicsFrame(payload(7));
  const state = updateMechanicsMotion(createMechanicsMotionState(), first, 100);
  assert.equal(updateMechanicsMotion(state, first, 120), state);
});

test("interpolation settles at the target frame", () => {
  const first = buildMechanicsFrame(payload(7));
  const changed = payload(7);
  changed.feature_trace[0] = { ...changed.feature_trace[0], raw_value: 99, normalized_value: 0.9, clamped_value: 0.9, directional_contribution: 0.9 };
  const target = buildMechanicsFrame(changed);
  assert.notDeepEqual(first, target);
  const state = updateMechanicsMotion(updateMechanicsMotion(createMechanicsMotionState(), first, 0), target, 100, 180);
  assert.deepEqual(getMechanicsMotionFrame(state, 280), target);
});

test("reduced motion snaps an in-flight frame to the supplied target", () => {
  const first = buildMechanicsFrame(payload(7));
  const changed = payload(7);
  changed.feature_trace[0] = { ...changed.feature_trace[0], normalized_value: 0.9, clamped_value: 0.9 };
  const target = buildMechanicsFrame(changed);
  const initial = updateMechanicsMotion(createMechanicsMotionState(), first, 0);
  const moving = updateMechanicsMotion(initial, target, 100);
  const snapped = updateMechanicsMotion(moving, target, 120, 0);
  assert.equal(snapped.duration, 0);
  assert.deepEqual(getMechanicsMotionFrame(snapped, 120), target);
});

test("stale data freezes an in-flight frame and reconnect resumes from that frame", () => {
  const first = buildMechanicsFrame(payload(7));
  const changed = payload(7);
  changed.feature_trace[0] = { ...changed.feature_trace[0], normalized_value: 0.8, clamped_value: 0.8, directional_contribution: 0.8 };
  const second = buildMechanicsFrame(changed);
  const initial = updateMechanicsMotion(createMechanicsMotionState(), first, 0);
  const moving = updateMechanicsMotion(initial, second, 100);
  const frozen = getMechanicsMotionFrame(moving, 150);
  const stale = markMechanicsStale(moving, 150);
  assert.equal(stale.stale, true);
  assert.deepEqual(getMechanicsMotionFrame(stale, 1000), frozen);
  const resumed = resumeMechanicsMotion(stale);
  assert.equal(resumed.stale, false);
  const latest = payload(7);
  latest.feature_trace[1] = { ...latest.feature_trace[1], normalized_value: 0.95, clamped_value: 0.95, directional_contribution: 0.95 };
  const nextFrame = buildMechanicsFrame(latest);
  const live = updateMechanicsMotion(resumed, nextFrame, 200);
  assert.equal(live.stale, false);
  assert.deepEqual(getMechanicsMotionFrame(live, 380), nextFrame);
});

test("vector hit testing is shared and selects the nearest payload position", () => {
  const frame = buildMechanicsFrame(payload(7));
  const first = frame.vectors[0];
  assert.equal(findMechanicsVectorAtPoint(frame, first.origin), first.name);
  assert.equal(findMechanicsVectorAtPoint(frame, { x: -2, y: -2 }), null);
});

test("selection opens only after deliberate vector or decision selection", () => {
  const initial = createMechanicsSelection();
  assert.deepEqual(initial, { selectedId: null, modalOpen: false });
  assert.deepEqual(selectMechanicsVector(initial, "volatility"), { selectedId: "volatility", modalOpen: true });
  assert.equal(selectMechanicsDecision().modalOpen, true);
  assert.deepEqual(dismissMechanicsSelection(), initial);
});

test("first-load state renders no modal or onboarding surface", () => {
  const initial = createMechanicsSelection();
  assert.equal(initial.modalOpen, false);
  assert.equal(initial.selectedId, null);
  const web = readFileSync(new URL("../../../apps/web/src/components/MechanicsScreen.tsx", import.meta.url), "utf8");
  const mobile = readFileSync(new URL("../../../apps/mobile/src/components/MobileMechanicsScreen.tsx", import.meta.url), "utf8");
  assert.match(web, /activeDomain\s*\?\s*createPortal\(<div className="qoin-vector-modal-backdrop"/);
  assert.match(web, /createPortal\([\s\S]*?qoin-vector-modal-backdrop[\s\S]*?document\.body/);
  assert.match(mobile, /selection\.modalOpen\s*\?\s*<DetailSheet/);
  for (const source of [web, mobile]) {
    assert.doesNotMatch(source, /<(Welcome|Onboarding|Tutorial)\b/i);
  }
});


import { formatDecisionExecutionOutcome, formatReplayExecutionOutcome, replayExecutionForDecision } from "../src/decisionExecution.ts";

test("live execution display helper renders provider, fill, fees and realized PnL", () => {
  assert.equal(
    formatDecisionExecutionOutcome([{
      provider: "binance_usdm", account_id: "account-1", status: "filled",
      fill_quantity: "0.5", fill_price: "100", fees: "0.02",
      fees_currency: "USDT", realized_pnl: "4.25",
    }]),
    "binance_usdm · account-1 · filled · 0.5 @ 100 · Fees 0.02 USDT · PnL 4.25",
  );
});

test("live execution display helper prioritizes a recorded skip reason", () => {
  assert.equal(
    formatDecisionExecutionOutcome([{ provider: "alpaca", status: "skipped", skip_reason: "risk gate blocked" }]),
    "Skipped: risk gate blocked",
  );
});

test("replay display helper uses the replay API fill and PnL without deriving values", () => {
  assert.equal(
    formatReplayExecutionOutcome({ status: "filled", fill_quantity: 2, fill_price: 50, realized_pnl: 7 }),
    "filled · 2 @ 50 · PnL 7",
  );
  assert.equal(formatReplayExecutionOutcome(null), "No simulated fill recorded for this replay decision.");
});


test("replay execution maps fills only to the exact originating decision id", () => {
  const fills = [
    { decision_id: "decision-a", ts_ms: 10, side: "Buy", quantity: "2", price: "100", fee: "0.1", realized_pnl: "0" },
    { decision_id: "decision-b", ts_ms: 20, side: "Sell", quantity: "2", price: "105", fee: "0.1", realized_pnl: "10" },
  ];
  const execution = replayExecutionForDecision("decision-b", fills, "USDT", "SELL");
  assert.equal(execution.status, "filled");
  assert.equal(execution.fills.length, 1);
  assert.equal(execution.fills[0].decision_id, "decision-b");
  assert.equal(execution.fills[0].realized_pnl, "10");
  assert.equal(execution.fills[0].fees_currency, "USDT");
  assert.equal(formatReplayExecutionOutcome(execution), "Filled Sell · 2 @ 105 · PnL 10 · Fees 0.1 USDT");
  assert.equal(replayExecutionForDecision("decision-missing", fills).status, "no_fill");
});


test("execution display suppresses opening zero PnL but keeps a closed breakeven result", () => {
  assert.equal(
    formatDecisionExecutionOutcome([{ status: "filled", realized_pnl: "0" }]),
    "Provider · filled",
  );
  assert.equal(
    formatDecisionExecutionOutcome([{ status: "closed", realized_pnl: "0" }]),
    "Provider · closed · PnL 0",
  );
  assert.equal(
    formatReplayExecutionOutcome({
      status: "filled", decision_action: "BUY",
      fills: [{ side: "Buy", quantity: "1", price: "100", realized_pnl: "0", fee: "0.1" }],
    }),
    "Filled Buy · 1 @ 100 · Fees 0.1",
  );
  assert.equal(
    formatReplayExecutionOutcome({
      status: "filled", decision_action: "CLOSE",
      fills: [{ side: "Sell", quantity: "1", price: "100", realized_pnl: "0", fee: "0.1" }],
    }),
    "Filled Sell · 1 @ 100 · PnL 0 · Fees 0.1",
  );
});

test("mechanics measurement is capped between zero and one", () => {
  assert.equal(mechanicsMeasure(0.42), 0.42);
  assert.equal(mechanicsMeasure(-0.42), 0.42);
  assert.equal(mechanicsMeasure(7), 1);
  assert.equal(mechanicsMeasure(-7), 1);
  assert.equal(mechanicsMeasure(0), 0);
  assert.equal(mechanicsMeasure(null), null);
  assert.equal(mechanicsMeasure(undefined), null);
  assert.equal(mechanicsMeasure(Number.NaN), null);
  assert.equal(formatMechanicsMeasure(0.5), "0.50");
  assert.equal(formatMechanicsMeasure(null), "–");
});
