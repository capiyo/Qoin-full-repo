import { useEffect, useState, type FormEvent } from "react";
import {
  priceQoinDerivative,
  type QoinDerivativePricingRequest,
  type QoinDerivativePricingResult,
} from "@qoin/core";
import "./DerivativesResearchPanel.css";

type Props = {
  initialSpot?: number | null;
  authenticated: boolean;
  onRequireAuth: () => void;
};

const numeric = (value: string, label: string, minimum?: number) => {
  const parsed = Number(value);
  if (!Number.isFinite(parsed) || (minimum !== undefined && parsed < minimum)) {
    throw new Error(`${label} must be a finite number${minimum !== undefined ? ` ≥ ${minimum}` : ""}.`);
  }
  return parsed;
};

const parseCurve = (raw: string, periods: number, label: string) => {
  const values = raw.split(",").map(value => Number(value.trim()));
  if (values.length !== periods || values.some(value => !Number.isFinite(value))) {
    throw new Error(`${label} must contain exactly ${periods} finite comma-separated values.`);
  }
  return [...values, ...Array.from({ length: 16 - periods }, () => 0)];
};

const format = (value: number | undefined) =>
  value == null || !Number.isFinite(value)
    ? "—"
    : value.toLocaleString(undefined, { maximumFractionDigits: 8 });

export default function DerivativesResearchPanel({ initialSpot, authenticated, onRequireAuth }: Props) {
  const [instrumentType, setInstrumentType] = useState<"option" | "forward" | "future" | "interest_rate_swap">("option");
  const [optionKind, setOptionKind] = useState<"call" | "put">("call");
  const [spot, setSpot] = useState(String(initialSpot && initialSpot > 0 ? initialSpot : 100));
  const [spotTouched, setSpotTouched] = useState(false);
  const [strike, setStrike] = useState("100");
  const [timeYears, setTimeYears] = useState("1");
  const [riskFreeRate, setRiskFreeRate] = useState("0.05");
  const [dividendYield, setDividendYield] = useState("0");
  const [volatility, setVolatility] = useState("0.2");
  const [multiplier, setMultiplier] = useState("1");
  const [storageCostRate, setStorageCostRate] = useState("0");
  const [notional, setNotional] = useState("1000000");
  const [fixedRate, setFixedRate] = useState("0.04");
  const [periods, setPeriods] = useState("3");
  const [discountFactors, setDiscountFactors] = useState("0.96, 0.92, 0.88");
  const [accrualFractions, setAccrualFractions] = useState("1, 1, 1");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [result, setResult] = useState<QoinDerivativePricingResult | null>(null);

  useEffect(() => {
    if (!spotTouched && initialSpot != null && Number.isFinite(initialSpot) && initialSpot > 0) setSpot(String(initialSpot));
  }, [initialSpot, spotTouched]);

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (!authenticated) { onRequireAuth(); return; }
    setBusy(true); setError(""); setResult(null);
    try {
      let request: QoinDerivativePricingRequest;
      if (instrumentType === "option") {
        request = {
          instrument_type: "option", kind: optionKind,
          spot: numeric(spot, "Spot", Number.MIN_VALUE),
          strike: numeric(strike, "Strike", Number.MIN_VALUE),
          time_years: numeric(timeYears, "Time to expiry", Number.MIN_VALUE),
          risk_free_rate: numeric(riskFreeRate, "Risk-free rate"),
          dividend_yield: numeric(dividendYield, "Dividend yield"),
          volatility: numeric(volatility, "Volatility", Number.MIN_VALUE),
          multiplier: numeric(multiplier, "Contract multiplier", Number.MIN_VALUE),
        };
      } else if (instrumentType === "forward") {
        request = {
          instrument_type: "forward",
          spot: numeric(spot, "Spot", Number.MIN_VALUE),
          risk_free_rate: numeric(riskFreeRate, "Risk-free rate"),
          dividend_yield: numeric(dividendYield, "Dividend yield"),
          time_years: numeric(timeYears, "Time to maturity", 0),
        };
      } else if (instrumentType === "future") {
        request = {
          instrument_type: "future",
          spot: numeric(spot, "Spot", Number.MIN_VALUE),
          risk_free_rate: numeric(riskFreeRate, "Risk-free rate"),
          dividend_yield: numeric(dividendYield, "Dividend yield"),
          time_years: numeric(timeYears, "Time to maturity", 0),
          storage_cost_rate: numeric(storageCostRate, "Storage cost rate", 0),
        };
      } else {
        const rawCount = numeric(periods, "Periods", 1);
        if (!Number.isInteger(rawCount) || rawCount > 16) throw new Error("Swap periods must be a whole number from 1 to 16.");
        const count = rawCount;
        request = {
          instrument_type: "interest_rate_swap",
          notional: numeric(notional, "Notional", Number.MIN_VALUE),
          fixed_rate: numeric(fixedRate, "Fixed rate"),
          discount_factors: parseCurve(discountFactors, count, "Discount factors"),
          accrual_fractions: parseCurve(accrualFractions, count, "Accrual fractions"),
          periods: count,
        };
      }
      const priced = await priceQoinDerivative(request);
      if (priced.execution_authorized !== false || priced.classification !== "research_estimate") {
        throw new Error("The pricing service returned an unexpected execution classification.");
      }
      setResult(priced);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : "Derivative valuation failed.");
    } finally {
      setBusy(false);
    }
  };

  const metrics = result?.result ?? {};
  return <section id="qoin-derivatives-research" className="qoin-derivatives-panel" aria-label="Derivatives research calculator">
    <header className="qoin-derivatives-heading">
      <div><span>DERIVATIVES RESEARCH</span><h2>Model valuation and sensitivities</h2><p>Options, forwards, futures and interest-rate swaps · Qoin derivatives V1.</p></div>
      <small>RESEARCH ONLY</small>
    </header>
    <form onSubmit={submit} className="qoin-derivatives-form">
      <label>Instrument type
        <select value={instrumentType} onChange={event => { setInstrumentType(event.target.value as typeof instrumentType); setResult(null); setError(""); }}>
          <option value="option">European option</option>
          <option value="forward">Forward</option>
          <option value="future">Future</option>
          <option value="interest_rate_swap">Interest-rate swap</option>
        </select>
      </label>
      {instrumentType === "option" ? <label>Option side
        <select value={optionKind} onChange={event => setOptionKind(event.target.value as typeof optionKind)}>
          <option value="call">Call</option><option value="put">Put</option>
        </select>
      </label> : null}
      {instrumentType === "interest_rate_swap" ? <>
        <label>Notional<input type="number" min="0.00000001" step="any" value={notional} onChange={event => setNotional(event.target.value)} /></label>
        <label>Fixed rate (decimal)<input type="number" step="any" value={fixedRate} onChange={event => setFixedRate(event.target.value)} /></label>
        <label>Periods (1–16)<input type="number" min="1" max="16" step="1" value={periods} onChange={event => setPeriods(event.target.value)} /></label>
        <label className="wide">Discount factors<input value={discountFactors} onChange={event => setDiscountFactors(event.target.value)} placeholder="0.96, 0.92, 0.88" /></label>
        <label className="wide">Accrual fractions<input value={accrualFractions} onChange={event => setAccrualFractions(event.target.value)} placeholder="1, 1, 1" /></label>
      </> : <>
        <label>Spot<input type="number" min="0.00000001" step="any" value={spot} onChange={event => { setSpotTouched(true); setSpot(event.target.value); }} /></label>
        {instrumentType === "option" ? <label>Strike<input type="number" min="0.00000001" step="any" value={strike} onChange={event => setStrike(event.target.value)} /></label> : null}
        <label>{instrumentType === "option" ? "Time to expiry (years)" : "Time to maturity (years)"}<input type="number" min={instrumentType === "option" ? "0.00000001" : "0"} step="any" value={timeYears} onChange={event => setTimeYears(event.target.value)} /></label>
        <label>Risk-free rate (decimal)<input type="number" step="any" value={riskFreeRate} onChange={event => setRiskFreeRate(event.target.value)} /></label>
        <label>Dividend yield (decimal)<input type="number" step="any" value={dividendYield} onChange={event => setDividendYield(event.target.value)} /></label>
        {instrumentType === "option" ? <>
          <label>Volatility (decimal)<input type="number" min="0.00000001" max="10" step="any" value={volatility} onChange={event => setVolatility(event.target.value)} /></label>
          <label>Contract multiplier<input type="number" min="0.00000001" step="any" value={multiplier} onChange={event => setMultiplier(event.target.value)} /></label>
        </> : null}
        {instrumentType === "future" ? <label>Storage cost rate (decimal)<input type="number" min="0" step="any" value={storageCostRate} onChange={event => setStorageCostRate(event.target.value)} /></label> : null}
      </>}
      <button type="submit" disabled={busy}>{busy ? "Calculating…" : "Calculate research valuation"}</button>
    </form>
    {error ? <p className="qoin-derivatives-error" role="alert">{error}</p> : null}
    {result ? <section className="qoin-derivatives-result" aria-live="polite">
      <div className="qoin-derivatives-result-heading"><strong>{result.instrument_type.replaceAll("_", " ")}</strong><span>{result.model} · {result.classification}</span></div>
      {result.instrument_type === "european_option" ? <div className="qoin-derivatives-metrics">
        <div><span>Theoretical price</span><strong>{format(metrics.theoretical_price)}</strong></div>
        <div><span>Delta</span><strong>{format(metrics.delta)}</strong></div>
        <div><span>Gamma</span><strong>{format(metrics.gamma)}</strong></div>
        <div><span>Vega / vol point</span><strong>{format(metrics.vega_per_vol_point)}</strong></div>
        <div><span>Theta / day</span><strong>{format(metrics.theta_per_day)}</strong></div>
        <div><span>Rho / rate point</span><strong>{format(metrics.rho_per_rate_point)}</strong></div>
      </div> : <div className="qoin-derivatives-single-value">
        <span>{result.instrument_type === "interest_rate_swap" ? "Payer swap NPV" : "Theoretical value"}</span>
        <strong>{format(metrics.payer_npv ?? metrics.theoretical_value)}</strong>
      </div>}
      <p>Execution authorized: <strong>No</strong>. This is a theoretical estimate, not a live quote, executable price, margin result or investment recommendation.</p>
    </section> : null}
    <footer className="qoin-derivatives-footnote">Rates and volatility use decimal inputs (0.20 = 20%). Option vega and rho are per percentage point; theta is per calendar day. Swap curves use one value per period, up to 16 periods.</footer>
  </section>;
}
