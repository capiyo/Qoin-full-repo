# Backtest implementation ledger

Branch: `master`
Repository: `capiyo/Qoin-full-repo`
Baseline: current repository state inspected from `master`; the previous conversation recorded HEAD `2bb7eb447c9cd7010157233c713e04f316e376bb`. Reconfirm the live HEAD before subsequent commits.

Rules: one commit per numbered checklist item; update this ledger in the same commit as each item. No build, test, lint, format, or typecheck commands are run. Proof is source inspection only and must be recorded exactly; unchecked means not complete.

| Item | Exact title | Status | Commit | Proof result |
|---|---|---|---|---|
| 1 | Alpaca market calendar and gaps. | [x] | `d5236206da4b43bf8f5d37ac94c7a5b16af107a6` | Source inspection: embedded 2015–2035 NYSE holiday/early-close table; America/New_York DST conversion; regular-session filtering and no-session rejection; Alpaca request uses split adjustment; adjustment mode is in source dataset identity and run config; shared runner resets rolling state and adaptive learner after configured gaps, with a fresh 60-minute Alpaca warm-up. No build or tests run. |
| 2 | Move Exness history into providers/exness/{mod.rs, config.rs, historical_stream.rs}. | [x] | `9b3bdcc36a67d6c7b9ba8095ca0036ccc36be43e` | Source inspection: history stream and handler moved to provider module; old handler removed from exness_api.rs; dispatch and module registration updated; compatibility alias registered; request class parsed and checked against descriptor. |
| 3 | Move Binance Spot and COIN-M into providers/binance_spot/ and providers/binance_coinm/. | [ ] | `18fd1a837c2a0f69d7acee1f5ec8ef1a127b64ce` | Source inspection confirms relocation, generic frontend calls, wrapper removal, and legacy route retargeting. Unchecked because Spot remains executable and provider dispatch still has per-provider match arms instead of registry-based handler lookup. | Source inspection confirms relocation, generic frontend calls, wrapper removal, and legacy route retargeting. Unchecked because Spot remains executable and provider dispatch still has per-provider match arms instead of registry-based handler lookup. | Source inspection: provider folders, config and stream modules, provider dispatch and deprecated aliases moved; frontend adapters use generic transport and four named wrappers removed. Spot remains historical-executable in existing code; checklist requires an explicit blocked response, which is not implemented, so item remains unchecked. |
| 4 | Shared execution simulator in backend/rust-axum/src/backtest_execution.rs. | [ ] | `ec8f6c59910dbc3453d269d563247cf9d0b36c7b` | Provider-neutral facade is called by all five providers but delegates to backtest.rs; margin, stop-out, equity lot/session rules, and stored assumptions remain unimplemented. | Added provider-neutral execution facade used by all five providers; it delegates to backtest.rs. Missing InstrumentSpec execution models, universal margin/stop-out, equity whole/fractional shares and session gating, and persisted assumptions; item remains unchecked. |
| 5 | Validation tools. | [ ] | `6e64d6a5d02f4a088438015545e5da1401364b13` | Leakage-safe fold planning and InSampleRange-constrained sweep primitives are present. No POST route, gateway, engine fold execution, state-carry orchestration, progress, or persisted sweep record. | Added bounded fold planning and a sweep callback restricted to InSampleRange; no route, gateway, fold execution, state-carry orchestration, progress, or persisted sweep record. |
| 6 | Metrics and diagnostics. | [ ] | `1222d033505802e98c920b58b061139cde2084a9` | Stored diagnostics include available execution metrics, per-window equity/drawdown, per-symbol summary, signal frequency and seeded bootstrap intervals. Unchecked because calibration/Brier, holding time, per-regime and learned/live agreement remain unavailable from current records. | Stored run diagnostics now include the available execution metrics, per-window equity/drawdown, per-symbol summary, signal frequency and seeded bootstrap intervals. Unchecked because calibration/Brier, holding time, per-regime and learned/live agreement are unavailable from current decision/fill records. |
| 7 | Replay API. | [ ] | pending commit below | Existing owner-scoped run summary/detail and fill reads exist. No persisted decision collection or complete 20-vector/probability/learned-live decision schema; separate cursor endpoints not added. |
| 8 | Frontend results view and controls. | [ ] | — | Not inspected |
| 9 | Test code and docs (written, not run). | [ ] | — | Not inspected |

## Decisions and limitations

- Preserve the engine, its five-minute windows, 60-minute warm-up, 20/80 decision flow, and live risk gates.
- Backtests remain simulation-only; never place or enable live orders.
- Persist derived state only; do not persist raw market history or introduce lookahead.
- Provider-specific names remain confined to provider folders, registry, per-provider frontend files, and documentation.
- The prior conversation's last recorded master HEAD was `2bb7eb447c9cd7010157233c713e04f316e376bb`; the live branch head must be checked before editing to detect any discrepancy.
- No executable verification commands will be run, per the owner's instruction. Source-level proof will be recorded without claiming compilation or test success.
