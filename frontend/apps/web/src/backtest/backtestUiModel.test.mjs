import test from "node:test";
import assert from "node:assert/strict";
import { getQoinCostScheduleRows } from "@qoin/core";

const field = (value, unit, availability = "available", source = "assumed", override_level = "provider_instrument_default", source_reference = "Qoin conservative simulation assumption; not a published rate.") => ({
  value, unit, availability, source, override_level, source_reference,
});

function schedule() {
  return {
    provider_id: "binance_usdm", instrument_id: "BTCUSDT", account_id: "account-1",
    commission: field(10, "basis_points_of_notional"),
    spread: field(5, "basis_points_of_mid_price"),
    slippage: field(5, "basis_points_of_fill_notional"),
    leverage: field(3, "leverage_multiple", "available", "assumed", "account", "User-configured leverage override."),
    initial_margin: field(0.34, "fraction_of_position_notional"),
    maintenance_margin: field(0.2, "fraction_of_position_notional"),
    funding: field(-2.5, "basis_points_per_funding_interval", "available", "published", "run", "https://fapi.binance.com/fapi/v1/fundingRate; observed historical rates."),
  };
}

test("shared replay presentation distinguishes Published, Assumed and override provenance", () => {
  const rows = getQoinCostScheduleRows(schedule());
  assert.equal(rows.find(row => row.key === "commission")?.sourceLabel, "Assumed");
  assert.equal(rows.find(row => row.key === "funding")?.sourceLabel, "Published");
  assert.equal(rows.find(row => row.key === "leverage")?.overrideLabel, "Account");
  assert.match(rows.find(row => row.key === "funding")?.sourceReference || "", /fapi\.binance\.com/);
  assert.equal(rows.find(row => row.key === "funding")?.valueLabel, "-2.5 basis points per funding interval");
});

test("shared replay presentation identifies unavailable and inapplicable fields", () => {
  const value = schedule();
  value.maintenance_margin = field(null, "fraction_of_position_notional", "unavailable", null, null, "Provider maintenance margin could not be verified.");
  value.funding = field(null, "basis_points_per_funding_interval", "not_applicable", null, null, "Spot execution does not apply periodic funding.");
  const rows = getQoinCostScheduleRows(value);
  assert.equal(rows.find(row => row.key === "maintenance_margin")?.valueLabel, "Unavailable");
  assert.equal(rows.find(row => row.key === "maintenance_margin")?.sourceLabel, null);
  assert.equal(rows.find(row => row.key === "funding")?.valueLabel, "Not applicable");
});
