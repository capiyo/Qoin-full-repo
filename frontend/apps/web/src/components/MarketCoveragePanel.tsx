import { useEffect, useState } from "react";
import { getQoinBrokerCatalogue, type QoinBrokerCatalogue, type QoinMarketClass } from "@qoin/core";
import "./MarketCoveragePanel.css";

const MARKET_LABELS: Record<QoinMarketClass, string> = {
  forex: "Forex",
  equity: "Stocks & equities",
  etf: "ETFs",
  index: "Indices",
  commodity: "Commodities",
  fixed_income: "Fixed income",
  futures: "Futures",
  options: "Options",
  forwards: "Forwards",
  perpetual_swaps: "Perpetual swaps",
  crypto_spot: "Crypto spot",
};

const COVERAGE_KEY: Record<QoinMarketClass, string> = {
  forex: "forex",
  equity: "equities",
  etf: "etfs",
  index: "indices_and_commodities",
  commodity: "indices_and_commodities",
  fixed_income: "fixed_income",
  futures: "futures",
  options: "options",
  forwards: "forwards",
  perpetual_swaps: "perpetual_swaps",
  crypto_spot: "crypto_spot",
};

export default function MarketCoveragePanel() {
  const [catalogue, setCatalogue] = useState<QoinBrokerCatalogue | null>(null);
  const [error, setError] = useState("");

  useEffect(() => {
    let active = true;
    getQoinBrokerCatalogue()
      .then(value => { if (active) setCatalogue(value); })
      .catch(reason => {
        if (active) setError(reason instanceof Error ? reason.message : "Market coverage could not be loaded.");
      });
    return () => { active = false; };
  }, []);

  return <section className="qoin-market-coverage" aria-label="Qoin multi-market coverage">
    <header className="qoin-market-coverage-heading">
      <div>
        <p className="eyebrow">MULTI-MARKET DATA</p>
        <h3>Markets supported by Qoin</h3>
        <p>Forex, stocks, derivatives and other markets share the same provider-independent engine. Coverage below distinguishes implemented adapters from data sources still to be connected.</p>
      </div>
      <span className="qoin-market-coverage-status">NOT CRYPTO-CENTERED</span>
    </header>
    {error ? <p className="qoin-market-coverage-message">{error}</p> : null}
    {!catalogue && !error ? <p className="qoin-market-coverage-message">Loading market coverage…</p> : null}
    {catalogue ? <>
      <div className="qoin-market-coverage-grid">
        {catalogue.market_classes.map(marketClass => {
          const coverage = catalogue.market_data_coverage[COVERAGE_KEY[marketClass]];
          const sources = coverage?.implemented_sources ?? [];
          return <article className="qoin-market-coverage-item" key={marketClass}>
            <div className="qoin-market-coverage-item-top">
              <strong>{MARKET_LABELS[marketClass]}</strong>
              <span className={sources.length ? "has-adapter" : "no-adapter"}>
                {sources.length ? "Adapter available" : "Not connected"}
              </span>
            </div>
            <p>{sources.length ? "Sources: " + sources.join(", ") : "No qualified live market-data adapter yet."}</p>
            {coverage?.limitations ? <small>{coverage.limitations}</small> : null}
            {coverage?.candidate_sources?.length ? <small className="qoin-market-coverage-candidates">Potential integrations: {coverage.candidate_sources.join(", ")}</small> : null}
          </article>;
        })}
      </div>
      <p className="qoin-market-coverage-footnote">
        {catalogue.derivatives_research.implemented_models.length
          ? "Derivative valuation models are available for research; " + (catalogue.derivatives_research.market_data_connected ? "market data is connected." : "this does not mean live derivatives chains or execution are connected.")
          : "Derivative market-data coverage is still being built."}
      </p>
    </> : null}
  </section>;
}
