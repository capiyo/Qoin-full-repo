import type { QoinCostField, QoinProviderCostSchedule } from "./qoinApi";

export type QoinCostScheduleRow = {
  key: keyof Omit<QoinProviderCostSchedule, "provider_id" | "instrument_id" | "account_id">;
  label: string;
  valueLabel: string;
  availabilityLabel: "Available" | "Unavailable" | "Not applicable";
  source: "published" | "assumed" | null;
  sourceLabel: "Published" | "Assumed" | null;
  overrideLabel: string;
  sourceReference: string;
};

const FIELD_LABELS: Array<[QoinCostScheduleRow["key"], string]> = [
  ["commission", "Commission"],
  ["spread", "Spread"],
  ["slippage", "Slippage"],
  ["leverage", "Leverage"],
  ["initial_margin", "Initial margin"],
  ["maintenance_margin", "Maintenance margin"],
  ["funding", "Funding"],
];

function overrideLabel(level: QoinCostField["override_level"]): string {
  switch (level) {
    case "run": return "Run";
    case "account": return "Account";
    case "provider_instrument_default": return "Provider/instrument default";
    default: return "—";
  }
}

export function presentQoinCostField(
  key: QoinCostScheduleRow["key"],
  label: string,
  field: QoinCostField,
): QoinCostScheduleRow {
  const availabilityLabel = field.availability === "not_applicable"
    ? "Not applicable"
    : field.availability === "unavailable" ? "Unavailable" : "Available";
  return {
    key,
    label,
    valueLabel: availabilityLabel !== "Available" || field.value == null
      ? availabilityLabel
      : `${field.value} ${field.unit.replaceAll("_", " ")}`,
    availabilityLabel,
    source: field.source,
    sourceLabel: field.source === "published" ? "Published" : field.source === "assumed" ? "Assumed" : null,
    overrideLabel: overrideLabel(field.override_level),
    sourceReference: field.source_reference || "No source reference was recorded.",
  };
}

export function getQoinCostScheduleRows(schedule: QoinProviderCostSchedule): QoinCostScheduleRow[] {
  return FIELD_LABELS.map(([key, label]) => presentQoinCostField(key, label, schedule[key]));
}
