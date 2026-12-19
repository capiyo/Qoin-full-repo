import test from "node:test";
import assert from "node:assert/strict";
import { isQoinBacktestSessionActive, qoinBacktestSessionSymbol } from "../src/backtestActivity.ts";

test("a backtest session is active while queued, running or recovering", () => {
  for (const status of ["queued", "running", "recovering"]) assert.equal(isQoinBacktestSessionActive({ status }), true);
  for (const status of ["completed", "failed", "cancelled"]) assert.equal(isQoinBacktestSessionActive({ status }), false);
  assert.equal(isQoinBacktestSessionActive(null), false);
  assert.equal(isQoinBacktestSessionActive(undefined), false);
});

test("the backtested symbol is read from the session request and upper-cased", () => {
  assert.equal(qoinBacktestSessionSymbol({ request: { symbol: "btcusdt" } }), "BTCUSDT");
  assert.equal(qoinBacktestSessionSymbol({ request: { instrument: " eurusd " } }), "EURUSD");
  assert.equal(qoinBacktestSessionSymbol({ request: {} }), null);
  assert.equal(qoinBacktestSessionSymbol({}), null);
  assert.equal(qoinBacktestSessionSymbol(null), null);
});
