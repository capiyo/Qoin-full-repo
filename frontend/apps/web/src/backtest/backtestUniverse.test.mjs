import assert from "node:assert/strict";
import test from "node:test";
import { buildBacktestSymbolUniverse } from "./backtestUniverse.mjs";

test("selected instrument is first and same-provider symbols are normalized and deduplicated", () => {
  assert.deepEqual(
    buildBacktestSymbolUniverse(" eurusd ", ["GBPUSD", "gbpusd", " btcusdt "]),
    ["EURUSD", "GBPUSD", "BTCUSDT"],
  );
});

test("Backtest universe is bounded to fifty symbols", () => {
  const values = Array.from({ length: 75 }, (_, index) => "SYM" + index);
  const result = buildBacktestSymbolUniverse("SELECTED", values);
  assert.equal(result.length, 50);
  assert.equal(result[0], "SELECTED");
  assert.equal(result[49], "SYM48");
});

test("invalid selected symbol and invalid maximum are rejected", () => {
  assert.throws(() => buildBacktestSymbolUniverse("", []), TypeError);
  assert.throws(() => buildBacktestSymbolUniverse("EURUSD\n", []), TypeError);
  assert.throws(() => buildBacktestSymbolUniverse("EURUSD", [], 51), RangeError);
});

test("invalid candidate symbols are skipped without widening the universe", () => {
  assert.deepEqual(
    buildBacktestSymbolUniverse("EURUSD", ["", "BAD\nSYMBOL", "EURUSD", "USDJPY"]),
    ["EURUSD", "USDJPY"],
  );
});
