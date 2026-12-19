import test from "node:test";
import assert from "node:assert/strict";
import {
  buildWalkForwardConfig,
  nextFillSort,
  openReplayDecision,
  parseFeeSensitivityValues,
  sortFillRows,
} from "./backtestUiModel.mjs";

test("results view sorts fill rows and toggles the selected sort direction", () => {
  const fills = [
    { order_id: "b", ts_ms: 20, realized_pnl: -2 },
    { order_id: "a", ts_ms: 10, realized_pnl: 3 },
    { order_id: "c", ts_ms: 30, realized_pnl: 1 },
  ];
  assert.deepEqual(sortFillRows(fills, "ts_ms", true).map(row => row.order_id), ["c", "b", "a"]);
  assert.deepEqual(sortFillRows(fills, "realized_pnl", false).map(row => row.order_id), ["b", "c", "a"]);
  assert.deepEqual(nextFillSort("ts_ms", true, "ts_ms"), { sortKey: "ts_ms", descending: false });
  assert.deepEqual(nextFillSort("ts_ms", false, "price"), { sortKey: "price", descending: true });
});

test("results view opens only a selected persisted decision", () => {
  const opened = [];
  assert.equal(openReplayDecision(value => opened.push(value), "decision-123"), true);
  assert.deepEqual(opened, ["decision-123"]);
  assert.equal(openReplayDecision(undefined, "decision-123"), false);
  assert.equal(openReplayDecision(value => opened.push(value), ""), false);
  assert.deepEqual(opened, ["decision-123"]);
});

test("walk-forward controls produce chronological training, evaluation and hold-out bounds", () => {
  const day = 86_400_000;
  const config = buildWalkForwardConfig({
    start: day, end: day * 30, trainDays: 10, evaluateDays: 3,
    stepDays: 3, holdoutDays: 5, folds: 4, carryState: true,
  });
  assert.deepEqual(config, {
    from_ms: day, to_ms: day * 30, train_ms: day * 10, evaluate_ms: day * 3,
    step_ms: day * 3, holdout_ms: day * 5, folds: 4, carry_state: true,
  });
  assert.equal(buildWalkForwardConfig({
    start: day, end: day * 10, trainDays: 10, evaluateDays: 3,
    stepDays: 3, holdoutDays: 5, folds: 4, carryState: false,
  }), null);
});

test("fee-sensitivity controls accept bounded numeric values and reject malformed input", () => {
  assert.deepEqual(parseFeeSensitivityValues("5, 10,15"), [5, 10, 15]);
  assert.equal(parseFeeSensitivityValues("5,NaN"), null);
  assert.equal(parseFeeSensitivityValues("-1,10"), null);
  assert.equal(parseFeeSensitivityValues("1001"), null);
  assert.equal(parseFeeSensitivityValues(Array(257).fill("1").join(",")), null);
});
