import assert from "node:assert/strict";
import test from "node:test";
import {
  LIVE_HOLD_DURATION_MS,
  liveHoldHasElapsed,
  liveHoldReleaseAction,
} from "./liveControlGesture.js";

test("Live requires the full 1.5 second hold", () => {
  assert.equal(LIVE_HOLD_DURATION_MS, 1_500);
  assert.equal(liveHoldHasElapsed(10_000, 11_499), false);
  assert.equal(liveHoldHasElapsed(10_000, 11_500), true);
});

test("releasing before the threshold cancels Live start", () => {
  assert.equal(liveHoldReleaseAction(false, false), "cancel");
});

test("a completed long press does not turn release into a stop", () => {
  assert.equal(liveHoldReleaseAction(false, true), "none");
});

test("a tap on an already running Live control stops it", () => {
  assert.equal(liveHoldReleaseAction(true, false), "stop");
  assert.equal(liveHoldReleaseAction(true, true), "stop");
});
