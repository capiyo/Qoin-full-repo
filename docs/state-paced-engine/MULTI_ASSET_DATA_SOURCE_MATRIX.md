# Multi-asset market-data source evaluation matrix

**Prepared:** 2026-12-10  
**Decision owner:** Qoin project owner  
**Status:** Candidate research only. No provider or historical dataset is approved for Qoin commercial/production use by this document.

## Platform requirement

Qoin supports crypto, forex, equities, futures, indices, and commodities from the outset. Provider adapters may be delivered incrementally. Provider selection is per asset class, venue, instrument, observation type, and entitlement. A provider's public API documentation or catalogue entry is not proof of Qoin's commercial rights, regional availability, or complete historical coverage.

## Candidate capability matrix

| Candidate | Candidate role | Evidence-backed coverage | Important limitations / verification still required |
|---|---|---|---|
| Databento | Primary candidate for exchange-grade futures; also evaluate for equities and indices | Historical/live/reference services; trades, top-of-book, L2/L3 order-book schemas, instrument definitions, statistics; futures include equity-index, rates, energy, agriculture, metals, FX, power, emissions and crypto contracts; datasets list multiple equity venues and index datasets. | Historical and live services have separate licensing/pricing. Verify exact exchange dataset entitlements, symbol history, open-interest/statistics fields, redistribution/display rights, commercial use, and Kenya contracting eligibility. Do not assume spot FX or spot crypto coverage from futures coverage. |
| Massive | Candidate for US equities, US futures, indices, global FX and crypto | REST, WebSocket and flat-file products; individual trades and quotes for supported products; futures contracts and product metadata; US equity historical ticks; global FX/crypto; index values. | US equities/options are US-only. Futures coverage is CME/CBOT/NYMEX/COMEX and business tiers are exchange-specific. Standard product does not offer full L2 depth. Individual plans are non-professional; business/customer-facing use needs the appropriate business agreement. Verify exchange fees, exact history per plan, aggressor-side availability and commercial rights. |
| Twelve Data | Candidate for international equities, FX, crypto and spot commodity reference/prices | Unified REST/WebSocket; equities, FX, crypto, ETFs/funds, 250+ exchanges/50+ countries; commodity spot prices including metals and energy; historical and real-time price/time-series APIs. | Publicly documented coverage does not establish tick-by-tick trade tape, aggressor side, full depth, futures contract-level data, or open-interest history. Verify exchange entitlements, intraday history by symbol/plan, commercial display/redistribution terms and API limits. |
| Finnhub (existing adapter) | Supplemental equities/FX/crypto and news/economic context | Existing Qoin adapter; docs describe real-time trade streams for US stocks, FX and crypto, plus premium candle history and international market products. | Existing adapter's feed is entitlement-dependent. Docs state some FX/crypto streams may return price updates with zero volume; US stock quotes are real-time while international stock real-time access is enterprise/partner-based. Do not interpret quote updates as centralized trade prints. Verify raw trade history, aggressor-side semantics and plan rights. |
| OANDA (candidate; separate from Qoin's existing Exness connector) | Account-specific FX quote/price source | FX pricing APIs and historical candles; account-specific live pricing. | OANDA documents that historical candles and account-specific live pricing may differ because they use different pricing segments. Treat as account/venue-specific data, not a consolidated global FX tape. Verify licensing, historical depth, regional availability and whether data may be retained for commercial research. |
| Coinbase / Kraken / other crypto venues | Direct crypto venue feeds | Qoin already has Coinbase Advanced Trade and Kraken Spot live trade adapters; Binance is another optional adapter. | Live trade feeds do not automatically provide historical imports, full depth, derivatives funding, open interest or liquidation history. Build and verify each source's historical and derivatives coverage independently. Binance Vision remains disabled pending terms review. |

## Candidate portfolio to investigate first

This is a research order, not a vendor purchase or authorization:

1. **Futures, including commodity and index futures:** Databento first for exchange-level trade/order-book and instrument-definition requirements; compare Massive business futures plans for CME, CBOT, NYMEX and COMEX where its fields and licensing suffice.
2. **Equities:** Databento for supported direct-feed venues and tick/depth research; Twelve Data for international breadth; Massive for US equities where its coverage and business license fit.
3. **Spot FX:** Twelve Data and Massive for broad indicative market coverage; OANDA or the existing broker connectors for account-specific executable quote context. Keep these source types distinct.
4. **Crypto spot and derivatives:** retain direct Coinbase/Kraken feeds as optional venues; compare licensed consolidated data for broad coverage and use exchange-specific feeds for derivatives fields such as funding and open interest.
5. **Indices:** Databento and Massive for supported index datasets; identify the index owner/distributor and terms for every index series. Do not substitute an index future or CFD quote for the index value.
6. **Spot commodities:** Twelve Data as a candidate for metals/energy spot reference series. For exchange-traded commodity futures, evaluate Databento and Massive futures products. Keep spot reference prices separate from futures contracts.

## Required acceptance checklist for every provider/dataset

Before enabling a historical or live source in a Qoin production or commercial research workflow, record and verify:

- Provider legal entity, contracting entity, country/region eligibility, product and exchange entitlements.
- Asset class, venue, instrument universe, native symbol, normalized identifier, contract multiplier, tick size, currency, expiry and session calendar where applicable.
- Observation types actually delivered: trades, aggressor side, bid/ask, L1, L2, L3, funding, open interest, index values, corporate actions, settlement and reference metadata.
- Historical start/end dates and granularity per symbol; gaps, corrections, duplicate policy, timestamp precision, timezone and event ordering.
- Live delivery method, latency/freshness, rate limits, reconnect/resume behavior and sequence-gap support.
- Whether history and live feeds are separately licensed; whether data can be stored, replayed, used to train/operate algorithms, used in backtests, displayed to customers, redistributed, or used to create derived products.
- Total cost including subscription, exchange fees, professional/non-professional status, user count, display fees, redistribution fees and overages.
- A representative sample export and schema validation for each required observation type.
- Dataset provenance and immutable identity: provider, dataset, instrument metadata version, query range, schema version, content hash, quality report and license/entitlement record.

## Non-negotiable data semantics

- Do not manufacture aggressor side from quote direction unless the provider supplies the required trade/quote sequence and the derivation is explicitly documented and validated.
- Do not equate broker tick volume with exchange-traded volume.
- Do not merge indicative FX quotes and executable broker prices into one series.
- Do not treat an index value as an index future or CFD.
- Do not splice futures expiries without point-in-time contract definitions and an explicit roll policy.
- Missing open interest, depth, trades, corporate actions or history remains missing. Candle proxies are plumbing fixtures only and are not trade-level performance evidence.
- Preserve provider/venue isolation unless a tested consolidation contract establishes semantic compatibility.

## Official references reviewed

- Databento docs and schemas: https://databento.com/docs ; https://databento.com/docs/datasets ; https://databento.com/docs/futures
- Databento historical/live/reference service distinction: https://databento.com/docs/quickstart/choose-service
- Massive REST coverage: https://massive.com/docs/rest
- Massive futures products and plan tiers: https://massive.com/futures ; https://massive.com/docs/rest/futures/overview
- Massive international coverage: https://massive.com/knowledge-base/article/does-massive-offer-international-data
- Massive history by asset class: https://massive.com/knowledge-base/article/how-much-historical-stock-data-does-massive-have
- Massive Level 2 limitation: https://massive.com/knowledge-base/article/does-massive-offer-level-2-data
- Twelve Data API docs and coverage: https://twelvedata.com/docs ; https://twelvedata.com/market-data ; https://twelvedata.com/commodities
- Finnhub API docs: https://finnhub.io/docs/api
- OANDA API plans: https://www.oanda.com/foreign-exchange-data-services/en/exchange-rates-api/api-plans/

## Decision state

The user has confirmed the six asset classes. This matrix does not select a paid provider, grant data rights, or authorize downloads. B-001 remains open until Qoin chooses its initial dataset/provider portfolio and the actual commercial/production terms and required fields are verified for each selected dataset.


## Initial forex source choice (user confirmed 2026-12-10)

Exness is Qoin's first forex source. Reuse the existing integration; do not create a second Exness adapter. There are two distinct surfaces:

- **Live account-scoped API:** authenticated signed Trader API and WebSocket quote ticks, gated by server-side credentials, linked-account ownership and account allowlist.
- **Historical public tick archive:** CSV/ZIP bid/ask quotes imported as historical_only events. These are indicative quotes, not executions, centralized trade prints, aggressor-side volume, executable size or fill liquidity.

The Exness history page calls its data an indicative reference for informational purposes. Verify the applicable Exness account/API and archive terms for Qoin's storage and commercial research use before enabling real-data state-paced backtests.

### Independent free-source candidates (not approved)

- **Dukascopy:** has broad historical FX/CFD tick exports, but its website terms appear to restrict use to personal/non-commercial purposes and prohibit constructing a database. Not suitable for Qoin commercial use without written permission.
- **TrueFX:** historical tick downloads are available at no charge, but the reviewed download page did not provide clear license/redistribution terms. Treat as unapproved until the provider confirms permitted uses in writing.
- **HistData:** free tick/M1 files are available, but the reviewed pages provide disclaimers rather than a clear data license. Treat as unapproved until the provider confirms permitted uses in writing.

A free download is not a commercial-use license. Do not scrape, download, cache or ingest these candidates into Qoin production research until the terms are resolved.

### State-paced integration gap

The existing Exness importer persists quote events to the shared historical event store. Phase 6's state-paced WindowSource currently has an in-memory historical source used by synthetic fixtures; the real Exness historical-event-to-state-paced-source bridge has not been verified/implemented. The general historical replay endpoint is a separate code path. Do not describe Exness as state-paced-backtest-ready until this bridge is implemented and tested with historical-only source filtering, venue/symbol isolation, strict chronological ordering, dataset identity, and quote-only semantics.
