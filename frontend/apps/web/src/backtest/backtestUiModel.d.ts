export type FillSortKey = "ts_ms" | "price" | "quantity" | "realized_pnl";
export function sortFillRows(fills: unknown[], sortKey: FillSortKey, descending: boolean): Array<Record<string, unknown>>;
export function nextFillSort(currentKey: FillSortKey, descending: boolean, nextKey: FillSortKey): { sortKey: FillSortKey; descending: boolean };
export function openReplayDecision(onOpen: ((decisionId: string) => void) | undefined, decisionId: string): boolean;
export function buildWalkForwardConfig(input: {
  start: number; end: number; trainDays: number; evaluateDays: number; stepDays: number;
  holdoutDays: number; folds: number; carryState: boolean;
}): { from_ms: number; to_ms: number; train_ms: number; evaluate_ms: number; step_ms: number; holdout_ms: number; folds: number; carry_state: boolean } | null;
export function parseFeeSensitivityValues(raw: string): number[] | null;
