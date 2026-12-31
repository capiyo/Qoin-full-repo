import React from "react";
import assert from "node:assert/strict";
import test from "node:test";
import { create } from "react-test-renderer";
import { getQoinCostScheduleRows } from "@qoin/core";
import { ReplayCostFieldCard } from "../components/ReplayCostPanel";

const baseField = (source: "published" | "assumed") => ({
  value: 5, unit: "basis_points_of_notional", availability: "available" as const,
  source, source_reference: source === "published" ? "https://provider.example/fees" : "Qoin conservative assumption; not a published rate.",
  override_level: "provider_instrument_default" as const,
});
const schedule = {
  provider_id: "binance_spot", instrument_id: "BTCUSDT", account_id: "account-1",
  commission: baseField("assumed"), spread: baseField("published"), slippage: baseField("assumed"),
  leverage: { ...baseField("assumed"), unit: "leverage_multiple" },
  initial_margin: { ...baseField("assumed"), unit: "fraction_of_position_notional" },
  maintenance_margin: { value: null, unit: "fraction_of_position_notional", availability: "not_applicable" as const, source: null, source_reference: "Spot has no leveraged maintenance margin.", override_level: null },
  funding: { value: null, unit: "basis_points_per_funding_interval", availability: "not_applicable" as const, source: null, source_reference: "Spot has no periodic funding.", override_level: null },
};

test("web replay cost cards render Published and Assumed source labels", () => {
  const rows = getQoinCostScheduleRows(schedule);
  const published = create(<ReplayCostFieldCard row={rows.find(row => row.key === "spread")!} />);
  const assumed = create(<ReplayCostFieldCard row={rows.find(row => row.key === "commission")!} />);
  const publishedText = JSON.stringify(published.toJSON());
  const assumedText = JSON.stringify(assumed.toJSON());
  assert.match(publishedText, /Published/);
  assert.match(assumedText, /Assumed/);
});
