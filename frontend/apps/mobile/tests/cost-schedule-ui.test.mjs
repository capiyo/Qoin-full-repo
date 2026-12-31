import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const source = readFileSync(new URL("../src/components/ReplayCostPanel.tsx", import.meta.url), "utf8");

test("mobile replay results render shared Published/Assumed provenance and source details", () => {
  assert.match(source, /getQoinCostScheduleRows\(schedule\)/);
  assert.match(source, /row\.sourceLabel/);
  assert.match(source, /row\.valueLabel/);
  assert.match(source, /row\.overrideLabel/);
  assert.match(source, /row\.sourceReference/);
});

test("mobile replay results expose durable account override read and write", () => {
  assert.match(source, /getQoinAccountCostOverrides/);
  assert.match(source, /putQoinAccountCostOverrides/);
  assert.match(source, /Save account overrides/);
});
