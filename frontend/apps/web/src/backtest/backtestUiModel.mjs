export function sortFillRows(fills, sortKey, descending) {
  const rows = fills.map(value => value && typeof value === "object" && !Array.isArray(value) ? value : {});
  rows.sort((left, right) => {
    const a = Number(left[sortKey]);
    const b = Number(right[sortKey]);
    const av = Number.isFinite(a) ? a : null;
    const bv = Number.isFinite(b) ? b : null;
    const order = av == null && bv == null ? 0 : av == null ? -1 : bv == null ? 1 : av - bv;
    return descending ? -order : order;
  });
  return rows.slice(0, 100);
}

export function nextFillSort(currentKey, descending, nextKey) {
  return currentKey === nextKey
    ? { sortKey: currentKey, descending: !descending }
    : { sortKey: nextKey, descending: true };
}

export function openReplayDecision(onOpen, decisionId) {
  if (typeof onOpen !== "function" || typeof decisionId !== "string" || !decisionId) return false;
  onOpen(decisionId);
  return true;
}

export function buildWalkForwardConfig({ start, end, trainDays, evaluateDays, stepDays, holdoutDays, folds, carryState }) {
  const day = 24 * 60 * 60_000;
  const trainMs = trainDays * day;
  const evaluateMs = evaluateDays * day;
  const stepMs = stepDays * day;
  const holdoutMs = holdoutDays * day;
  if (![start, end, trainMs, evaluateMs, stepMs, holdoutMs].every(Number.isSafeInteger)
      || start <= 0 || end <= start
      || [trainMs, evaluateMs, stepMs, holdoutMs].some(value => value <= 0)
      || !Number.isInteger(folds) || folds < 2 || folds > 20
      || start + trainMs + evaluateMs > end - holdoutMs) return null;
  return { from_ms: start, to_ms: end, train_ms: trainMs, evaluate_ms: evaluateMs,
    step_ms: stepMs, holdout_ms: holdoutMs, folds, carry_state: Boolean(carryState) };
}

export function parseFeeSensitivityValues(raw) {
  if (typeof raw !== "string") return null;
  const values = raw.split(",").map(value => Number(value.trim()));
  if (!values.length || values.length > 256 || values.some(value => !Number.isFinite(value) || value < 0 || value > 1000)) return null;
  return values;
}
