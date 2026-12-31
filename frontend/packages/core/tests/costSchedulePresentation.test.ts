import assert from "node:assert/strict";
import test from "node:test";
import type { QoinCostField, QoinProviderCostSchedule } from "../src/qoinApi";
import { getQoinCostScheduleRows, presentQoinCostField } from "../src/costSchedulePresentation";

function field(overrides: Partial<QoinCostField> = {}): QoinCostField {
  return {
    value: 12.5,
    unit: "basis_points_of_notional",
    availability: "available",
    source: "assumed",
    source_reference: "Qoin conservative simulation assumption; not a provider-published rate.",
    override_level: "provider_instrument_default",
    ...overrides,
  };
}

function schedule(): QoinProviderCostSchedule {
  return {
    provider_id: "binance_usdm",
    instrument_id: "BTCUSDT",
    account_id: "account-1",
    commission: field(),
    spread: field({ source: "published", source_reference: "https://example.com/official-fees", override_level: "run" }),
    slippage: field({ override_level: "account" }),
    leverage: field({ value: 5, unit: "leverage_multiple" }),
    initial_margin: field({ value: 0.2, unit: "fraction_of_position_notional" }),
    maintenance_margin: field({ value: 0.05, unit: "fraction_of_position_notional" }),
    funding: field({ value: null, availability: "unavailable", source: null, source_reference: "No verified provider funding history.", override_level: null }),
  };
}

test("shared cost rows visibly distinguish Published and Assumed provenance and override source", () => {
  const rows = getQoinCostScheduleRows(schedule());
  assert.equal(rows.find((row) => row.key === "commission")?.sourceLabel, "Assumed");
  assert.equal(rows.find((row) => row.key === "spread")?.sourceLabel, "Published");
  assert.equal(rows.find((row) => row.key === "spread")?.overrideLabel, "Run");
  assert.equal(rows.find((row) => row.key === "slippage")?.overrideLabel, "Account");
  assert.match(rows.find((row) => row.key === "spread")?.sourceReference || "", /^https:\/\//);
});

test("shared cost rows preserve unavailable and not-applicable states without inventing a value", () => {
  const unavailable = presentQoinCostField("funding", "Funding", field({
    value: null, availability: "unavailable", source: null, source_reference: "Financing is not verified.", override_level: null,
  }));
  assert.equal(unavailable.valueLabel, "Unavailable");
  assert.equal(unavailable.sourceLabel, null);
  assert.equal(unavailable.sourceReference, "Financing is not verified.");

  const notApplicable = presentQoinCostField("funding", "Funding", field({
    value: null, availability: "not_applicable", source: null, source_reference: "Spot execution has no periodic funding.", override_level: null,
  }));
  assert.equal(notApplicable.valueLabel, "Not applicable");
  assert.equal(notApplicable.availabilityLabel, "Not applicable");
});
