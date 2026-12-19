export type BacktestActivitySession = { status?: string; request?: unknown } | null | undefined;
const ACTIVE_STATUSES = ["queued", "running", "recovering"];
const SYMBOL_KEYS = ["symbol", "instrument", "instrument_id", "engine_symbol", "pair"];

/** True while an autonomous backtest session is queued, running or recovering. */
export function isQoinBacktestSessionActive(session: BacktestActivitySession): boolean {
  return Boolean(session && typeof session.status === "string" && ACTIVE_STATUSES.includes(session.status));
}

/** Upper-case instrument symbol a backtest session was started for, or null when its request does not name one. */
export function qoinBacktestSessionSymbol(session: BacktestActivitySession): string | null {
  const request = session?.request;
  if (!request || typeof request !== "object") return null;
  for (const key of SYMBOL_KEYS) {
    const value = (request as Record<string, unknown>)[key];
    if (typeof value === "string" && value.trim()) return value.trim().toUpperCase();
  }
  return null;
}
