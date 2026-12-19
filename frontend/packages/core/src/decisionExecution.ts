export type DecisionExecutionDisplayAttempt = {
  provider?: string | null;
  account_id?: string | null;
  status?: string | null;
  skip_reason?: string | null;
  fill_price?: string | number | null;
  fill_quantity?: string | number | null;
  fees?: string | number | null;
  fees_currency?: string | null;
  realized_pnl?: string | number | null;
};

export function formatDecisionExecutionOutcome(attempts: DecisionExecutionDisplayAttempt[]): string {
  if (!attempts.length) return "No execution attempt recorded";
  return attempts.map(attempt => {
    if (attempt.skip_reason) return "Skipped: " + attempt.skip_reason;
    const status = (attempt.status || "unknown").replaceAll("_", " ");
    const fill = attempt.fill_quantity != null && attempt.fill_price != null
      ? " · " + attempt.fill_quantity + " @ " + attempt.fill_price : "";
    const fees = attempt.fees == null ? "" : " · Fees " + attempt.fees + (attempt.fees_currency ? " " + attempt.fees_currency : "");
    const pnl = attempt.realized_pnl == null ? "" : " · PnL " + attempt.realized_pnl;
    return (attempt.provider || "Provider") + (attempt.account_id ? " · " + attempt.account_id : "") + " · " + status + fill + fees + pnl;
  }).join(" | ");
}

export function formatReplayExecutionOutcome(execution: {
  status?: string;
  skip_reason?: string | null;
  fill_price?: string | number | null;
  fill_quantity?: string | number | null;
  realized_pnl?: string | number | null;
  fees?: string | number | null;
  fees_currency?: string | null;
} | null | undefined): string {
  if (!execution) return "No simulated fill recorded for this replay decision.";
  if (execution.skip_reason) return "Skipped: " + execution.skip_reason;
  return (execution.status ?? "Simulated") +
    (execution.fill_quantity != null && execution.fill_price != null ? " · " + execution.fill_quantity + " @ " + execution.fill_price : "") +
    (execution.realized_pnl != null ? " · PnL " + execution.realized_pnl : "") +
    (execution.fees != null ? " · Fees " + execution.fees + (execution.fees_currency ? " " + execution.fees_currency : "") : "");
}
