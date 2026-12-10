# State-paced engine blockers

## B-001 — Binance Vision dataset license for Qoin use

**Status:** Open — blocks downloading, caching, or using Binance Vision data in any Qoin commercial/production workflow.

**Evidence (provisional):** The prior review recorded Binance Vision Dataset Terms v1.0, last updated 2026-08-26, as granting a CC BY-NC-SA 4.0 non-commercial license and restricting use to non-commercial research/personal non-production use absent separate written authorization. The project owner has not verified or accepted that interpretation; it is not a legal determination. Treat the terms as potentially restrictive until the provider's current terms are independently reviewed and the user decides.

**Impact:** The requested USD-M individual-trade and metrics archive is technically suitable for research, but must not be downloaded, cached, ingested, or used for Qoin commercial/production backtests or signals unless Qoin obtains a written Binance enterprise data license. Phase 6 may continue with the HistoricalWindowSource contract and synthetic/mock fixtures, but the Binance archive adapter must remain disabled and no strategy-performance claim may be made from Vision data until authorization is documented.

**Required resolution:** Obtain and record written authorization covering Qoin's intended use, or confirm that the dataset use is strictly personal, non-commercial, and non-production. Do not infer permission from public download access.

**Primary source:** https://github.com/binance/binance-public-data/blob/master/TERMS_AND_CONDITIONS.md (sections 3–4).

## B-002 — Daily realized-loss source and denominator for state-paced positions

**Status:** Open — blocks enabling the state-paced position lifecycle.

**Missing definition:** The original design requires a model-independent daily-loss hard stop, but does not specify its scope (session or account), denominator (for example, equity or notional), aggregation formula, day boundary/timezone, or authoritative source. The state-paced position schema is session-scoped and does not identify a broker account or capital base. Existing broker-account risk snapshots are account-scoped currency PnL and are not mapped to these sessions.

**Impact:** Do not infer a daily realized-loss bps formula or compare unlike units. The hard-risk helper can accept an explicit daily-loss bps input, but the live handler must not fabricate one. Keep new state-paced position entries disabled until this input is defined and supplied. Existing broker risk checks and idempotency remain unchanged; no order submission is introduced.

**Required resolution:** The user must specify the loss scope, denominator, aggregation/timezone, and authoritative source (or an existing risk snapshot that already supplies the required bps value). Stop-loss bps, maximum hold duration, relationship-decay threshold, and position size also have no inferred defaults; the code accepts them only as an explicit complete configuration.
