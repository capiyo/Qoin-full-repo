/**
 * Build a deterministic, bounded universe for one same-provider Backtest session.
 * The selected instrument is always first; duplicate native symbols are collapsed.
 */
export function buildBacktestSymbolUniverse(selectedSymbol, candidates, maximum = 50) {
  if (!Number.isInteger(maximum) || maximum < 1 || maximum > 50) {
    throw new RangeError("Backtest universe maximum must be between 1 and 50.");
  }
  const normalize = (value) => typeof value === "string"
    ? value.trim().toUpperCase()
    : "";
  const hasControl = typeof selectedSymbol === "string" && /[\u0000-\u001f\u007f]/.test(selectedSymbol);
  const selected = hasControl ? "" : normalize(selectedSymbol);
  if (!selected || selected.length > 128 || /[\u0000-\u001f\u007f]/.test(selected)) {
    throw new TypeError("A valid selected Backtest instrument is required.");
  }
  const seen = new Set([selected]);
  const symbols = [selected];
  for (const candidate of candidates) {
    const symbol = normalize(candidate);
    if (!symbol || symbol.length > 128 || /[\u0000-\u001f\u007f]/.test(symbol) || seen.has(symbol)) continue;
    seen.add(symbol);
    symbols.push(symbol);
    if (symbols.length >= maximum) break;
  }
  return symbols;
}
