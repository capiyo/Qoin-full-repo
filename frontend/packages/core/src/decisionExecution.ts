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
    const closed = /close|closed|liquidat|reduce/.test(status);
    const pnl = attempt.realized_pnl == null || (Number(attempt.realized_pnl) === 0 && !closed) ? "" : " · PnL " + attempt.realized_pnl;
    return (attempt.provider || "Provider") + (attempt.account_id ? " · " + attempt.account_id : "") + " · " + status + fill + fees + pnl;
  }).join(" | ");
}

export type ReplayExecutionFill = {
  decision_id: string;
  ts_ms: number;
  side: string;
  quantity: string | number;
  price: string | number;
  fee: string | number;
  realized_pnl: string | number;
  forced_liquidation?: boolean;
};

export function replayExecutionForDecision(
  decisionId: string,
  fills: ReplayExecutionFill[],
  feesCurrency?: string,
  decisionAction?: string,
): { status: string; decision_action?: string; fills: Array<ReplayExecutionFill & { fees_currency?: string }> } {
  const matching = fills.filter(fill => fill.decision_id === decisionId);
  return {
    status: matching.length ? "filled" : "no_fill",
    decision_action: decisionAction,
    fills: matching.map(fill => ({ ...fill, fees_currency: feesCurrency })),
  };
}

export function formatReplayExecutionOutcome(execution: {
  status?: string;
  decision_action?: string;
  skip_reason?: string | null;
  fills?: Array<{
    side?: string; fill_price?: string | number | null; fill_quantity?: string | number | null;
    price?: string | number | null; quantity?: string | number | null;
    realized_pnl?: string | number | null; fee?: string | number | null; fees?: string | number | null;
    fees_currency?: string | null; forced_liquidation?: boolean;
  }>;
  fill_price?: string | number | null;
  fill_quantity?: string | number | null;
  realized_pnl?: string | number | null;
  fees?: string | number | null;
  fees_currency?: string | null;
} | null | undefined): string {
  if (!execution) return "No simulated fill recorded for this replay decision.";
  if (execution.skip_reason) return "Skipped: " + execution.skip_reason;
  if (execution.fills) {
    if (!execution.fills.length) return "No simulated fill recorded for this replay decision.";
    return execution.fills.map(fill =>
      (fill.forced_liquidation ? "Forced liquidation" : "Filled " + (fill.side ?? ""))
      + (fill.quantity != null && fill.price != null ? " · " + fill.quantity + " @ " + fill.price : "")
      + (fill.realized_pnl != null && (execution.decision_action?.toUpperCase() === "CLOSE" || Number(fill.realized_pnl) !== 0 || fill.forced_liquidation) ? " · PnL " + fill.realized_pnl : "")
      + (fill.fee != null || fill.fees != null ? " · Fees " + (fill.fee ?? fill.fees) + (fill.fees_currency ? " " + fill.fees_currency : "") : "")
    ).join(" | ");
  }
  if (execution.status === "no_fill") return "No simulated fill recorded for this replay decision.";
  return (execution.status ?? "Simulated")
    + (execution.fill_quantity != null && execution.fill_price != null ? " · " + execution.fill_quantity + " @ " + execution.fill_price : "")
    + (execution.realized_pnl != null ? " · PnL " + execution.realized_pnl : "")
    + (execution.fees != null ? " · Fees " + execution.fees + (execution.fees_currency ? " " + execution.fees_currency : "") : "");
}
