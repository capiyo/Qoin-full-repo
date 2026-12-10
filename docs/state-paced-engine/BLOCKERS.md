# State-paced engine blockers

## B-001 — Binance Vision dataset license for Qoin use

**Status:** Open — blocks downloading, caching, or using Binance Vision data in any Qoin commercial/production workflow.

**Evidence (provisional):** The prior review recorded Binance Vision Dataset Terms v1.0, last updated 2026-08-26, as granting a CC BY-NC-SA 4.0 non-commercial license and restricting use to non-commercial research/personal non-production use absent separate written authorization. The project owner has not verified or accepted that interpretation; it is not a legal determination. Treat the terms as potentially restrictive until the provider's current terms are independently reviewed and the user decides.

**Impact:** The requested USD-M individual-trade and metrics archive is technically suitable for research, but must not be downloaded, cached, ingested, or used for Qoin commercial/production backtests or signals unless Qoin obtains a written Binance enterprise data license. Phase 6 may continue with the HistoricalWindowSource contract and synthetic/mock fixtures, but the Binance archive adapter must remain disabled and no strategy-performance claim may be made from Vision data until authorization is documented.

**Required resolution:** Obtain and record written authorization covering Qoin's intended use, or confirm that the dataset use is strictly personal, non-commercial, and non-production. Do not infer permission from public download access.

**Primary source:** https://github.com/binance/binance-public-data/blob/master/TERMS_AND_CONDITIONS.md (sections 3–4).
