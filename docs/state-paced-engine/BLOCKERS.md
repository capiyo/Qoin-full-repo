# State-paced engine blockers

## B-001 — Binance Vision dataset license for Qoin use

**Status:** Open — blocks downloading, caching, or using Binance Vision data in any Qoin commercial/production workflow.

**Evidence:** Binance Vision Dataset Terms v1.0, last updated 2026-08-26, grant a CC BY-NC-SA 4.0 non-commercial license. The terms restrict permitted use to academic research, non-monetized educational projects, personal non-production historical backtesting, and non-commercial open-source evaluations. They expressly exclude commercial licensing absent a separate written enterprise data license and prohibit integration into commercial financial products or trading bot platforms.

**Impact:** The requested USD-M individual-trade and metrics archive is technically suitable for research, but must not be downloaded, cached, ingested, or used for Qoin commercial/production backtests or signals unless Qoin obtains a written Binance enterprise data license. Phase 6 may continue with the HistoricalWindowSource contract and synthetic/mock fixtures, but the Binance archive adapter must remain disabled and no strategy-performance claim may be made from Vision data until authorization is documented.

**Required resolution:** Obtain and record written authorization covering Qoin's intended use, or confirm that the dataset use is strictly personal, non-commercial, and non-production. Do not infer permission from public download access.

**Primary source:** https://github.com/binance/binance-public-data/blob/master/TERMS_AND_CONDITIONS.md (sections 3–4).
