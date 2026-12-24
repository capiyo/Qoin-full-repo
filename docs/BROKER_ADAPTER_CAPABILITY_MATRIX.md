# Qoin broker adapter capability matrix

Last source inspection: 2026-12-24. This is an implementation-status record, not a certification of production readiness. The Binance Spot adapter ownership refactor was committed as `d416be185e72840c89b8fbc8b04f90e928ec75e0`.

## Status rules

- **Registered** means the adapter is constructed and inserted into the runtime `BrokerRegistry`.
- **Read-only / market-data** means provider requests are implemented but live order entry is explicitly unsupported.
- **Partial execution** means only named order lifecycle operations are implemented; this does not authorize new live entries.
- **Historical only** means a replay/backtest adapter exists, not a live broker account adapter.
- **Not registered** means no runtime broker adapter registration was found in `routes/mod.rs`.
- **Production verified** requires provider sandbox/production evidence and passing relevant CI. No provider is marked production verified by this source inspection.

## Provider matrix

| Provider | Runtime registration | Source-backed capability status | Important blockers visible in source |
|---|---|---|---|
| Exness | Yes | Owner-scoped adapter and signed API client; execution and account lifecycle code exists. | Must verify full provider-side order/fill/position lifecycle and sandbox evidence; do not infer readiness from adapter presence. |
| Binance USD-M | Yes | Dedicated broker adapter registered; historical stream and futures REST support also exist. | Must verify account-scoped credentials, entry protection, order lifecycle, margin and reconciliation against provider sandbox. |
| Binance Spot | Yes | Account-scoped catalogue and public ticker streaming adapter. Its module comments explicitly keep trading, valuation snapshots, protective orders and reconciliation fail-closed. | No live trading readiness; account valuation and complete order lifecycle remain to be implemented and verified. Adapter implementation has now been moved to `src/providers/binance_spot/broker_adapter.rs`; the former root path is a compatibility re-export only. |
| Binance COIN-M | No | Historical provider/configuration and contract-normalization code exist. | No COIN-M `BrokerAdapter` registration was found in runtime startup; historical support is not live account/execution support. |
| Alpaca | Yes | Owner-scoped broker adapter and historical market-data integration exist. | Verify all supported order types, protection, fills, account snapshots and reconciliation with paper/sandbox evidence. |
| IG | Yes | OAuth-backed account-scoped discovery, instrument metadata, quote streaming and position inventory/reconciliation are implemented. | `submit_order`, `order_status`, `cancel_order`, margin and authoritative account snapshot return Unsupported; live entry is not ready. |
| cTrader | Yes | OAuth-backed symbol discovery/specifications, streaming quotes, position/order reconciliation, cancellation and amendments are implemented. | `submit_order` is explicitly Unsupported; account snapshot/margin normalization are unsupported. Live entry is not ready. |
| Binance Options | No | Public EAPI catalogue/trade/depth scanning and adaptive feature registration exist. | No account-scoped broker adapter registration or verified options execution lifecycle found. Public scanner integration is not an execution adapter. |

## Runtime registration evidence

Runtime construction in `backend/rust-axum/src/routes/mod.rs` registers:

- `binance_spot`
- `binance_usdm`
- `exness`
- `alpaca`
- `oanda`
- `ig`
- `ctrader`

It does not register `binance_coinm` or `binance_options`.

The provider metadata in `backend/rust-axum/src/providers/mod.rs` currently sets `live_ready: false` for the listed provider descriptors. Keep that fail-closed posture until each provider independently satisfies the live-entry conformance contract.

## Required completion sequence

1. Implement and register a native Binance COIN-M account adapter, including inverse-contract quantity, margin, settlement and order normalization.
2. Complete Binance Spot account snapshots and trading lifecycle only after permission scopes, attached protection, idempotency and reconciliation are verified.
3. Complete IG account valuation/margin normalization and native protected order entry, order status and cancellation/reconciliation.
4. Complete cTrader account valuation/margin normalization and native protected order entry, then verify the existing cancel/amend/reconciliation lifecycle.
5. Verify Exness, Binance USD-M and Alpaca against provider sandboxes; source presence and unit tests alone do not establish live readiness.
6. Decide and document Binance Options account/execution scope separately from public EAPI scanning. Implement only operations officially supported by the applicable API.
7. Keep funding and withdrawals disabled unless provider-native submission and authoritative transaction reconciliation are implemented.
8. Run and retain the actual provider-specific CI and sandbox evidence for each provider.

## Verification record

At the time of this inspection, the latest visible commit was `945f275dd369765a2ff12084c2461403cb03f913`. Its visible push workflow result was an engine-check success only. That result does not certify any broker adapter. No sandbox or production provider verification is asserted in this document.
