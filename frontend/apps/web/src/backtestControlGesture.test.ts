import assert from "node:assert/strict";
import test from "node:test";
import {
  BACKTEST_HOLD_DURATION_MS,
  backtestHoldHasElapsed,
  backtestHoldReleaseAction,
} from "./liveControlGesture.js";

test("running Backtest opens its details only after the full long press", () => {
  assert.equal(BACKTEST_HOLD_DURATION_MS, 1_500);
  assert.equal(backtestHoldHasElapsed(20_000, 21_499), false);
  assert.equal(backtestHoldHasElapsed(20_000, 21_500), true);
});

test("long-pressing a running Backtest opens details without stopping it", () => {
  assert.equal(backtestHoldReleaseAction(true, true), "open");
});

test("tapping a running Backtest still stops it", () => {
  assert.equal(backtestHoldReleaseAction(true, false), "stop");
});

test("long-pressing an idle Backtest does not start or stop it", () => {
  assert.equal(backtestHoldReleaseAction(false, true), "none");
});

test("invalid pointer timestamps cannot trigger a Backtest long press", () => {
  assert.equal(backtestHoldHasElapsed(Number.NaN, 21_500), false);
  assert.equal(backtestHoldHasElapsed(20_000, Number.POSITIVE_INFINITY), false);
});
