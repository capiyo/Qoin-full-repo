# Backtest implementation audit and design note

Audit target: `master` (inspected 2026-12-16). This note records the source state before extending the backtester. It does not claim production readiness or profitability.

## Existing implementation

- `state_paced.rs` defines the state-paced session, five-minute default cadence, rolling window summaries, checkpoint state, and default 60-minute learning-only interval. Its persisted `WindowSummary` alias is `WindowSummary<7>`; the current state and force observation are seven-dimensional, not twenty-dimensional.
- `state_paced_backtest.rs` has a generic sequential `WindowSource`, a historical `HistoricalStream` adapter, a live stream adapter, a bounded Mongo historical source, canonical instrument resolution, and a runner that reuses `MomentAccumulator<7>`, `WindowRing<7>`, the shared state update path, and `qoin_vector_engine::decide`. It enforces chronological event ordering, range/provenance checks, data-mode checks, and learning-only decisions.
- The runner persists compact run metadata and decision records; the Phase 8 endpoint is `POST /api/v1/backtest/state-paced`, forwarded to Axum `POST /internal/backtest/state-paced/mongo`. It reads already-preserved `historical_only` Mongo records and does not import data.
- Synthetic fixture tests cover the warm-up boundary, deterministic run/dataset identity, and a future-extension check showing that appending later events does not alter an earlier committed decision.
- `broker_contract.rs` contains broker-neutral instrument and execution contracts. The repository also has separate historical replay / execution-cost modules and Python seven-force reference/parity research.

## Material gaps against the requested system

1. **Schema mismatch must be resolved before implementation:** the current state-paced engine and stored vector traces are seven-dimensional. The requested engine contract says twenty variables and twenty-vector state logs. Silently padding, renaming, or synthesizing thirteen variables would invalidate parity.
2. **Window isolation is not yet an enforced public capability boundary:** the current source yields individual `MarketEvent` values. A `CapturingHistoricalStream` explicitly accumulates a `Vec<MarketEvent>` for a later consumer. The runner must instead receive an opaque current-window value only, with no history/future accessor, and execution must consume only the current and subsequent replay-clock windows.
3. **Production historical acquisition is not complete:** the Mongo source only reads rows already stored in the retired `market_events` collection. Phase 6 marks real-source use blocked pending B-001 data-rights/source authorization. No provider API implementation or approved import/cache contract is established by that document.
4. **This state-paced endpoint is decisions-only:** its documented response has no simulated fills, position/equity ledger, PnL, drawdown, costs, margin, stop-outs, or broker-schedule commission model. Existing generic replay/cost workflows are separate and are not evidence that the state-paced runner is execution-complete.
5. **Validation and analytics are incomplete for the requested outcome:** the inspected state-paced flow does not provide rolling walk-forward and purged/out-of-sample evaluation, leakage-safe parameter sweeps, bootstrap confidence bands, full portfolio metrics, calibration diagnostics, or learned-versus-live agreement reports.
6. **Replay/API/UI acceptance is incomplete:** the Phase 8 panel starts a bounded historical decision replay and shows run metadata/recent decisions. It is not the requested complete run configuration, progress stream, equity/drawdown analytics, and full decision-to-Mechanics replay experience.
7. **Current-head verification is required:** documentation cites older CI runs/branch heads. They do not establish that the present `master` head passes the requested Rust and Python commands.

## Implementation sequence

- Wire the adaptive schema discovery and relationship learner into provider adapters, live Mechanics, persisted session checkpoints, and the backtest runner. Keep legacy seven-dimensional V1 records readable through an explicit versioned migration path; never pad or fabricate missing coordinates. Historical source authorization remains a separate blocker.
- Introduce a replay-clock-driven `next_window()` source whose returned window is an owned, immutable, single-window capability; the engine receives no source handle, cursor, raw-history collection, or future-window API.
- Move live and backtest ingestion through the same window transition/decision function. Keep warm-up and 20/80 weights fixed by the agreed engine contract; add boundary and adversarial future/past-access tests.
- Implement next-window fills and an instrument-aware accounting ledger behind the shared broker/instrument contracts. Keep the simulator isolated from broker submission and test costs, partial fills, leverage, margin and stop-outs deterministically.
- Add chronological walk-forward/OOS and train-only parameter selection, then metrics and persisted derived replay traces. Raw source data stays outside MongoDB engine state; persist only provenance/digests and derived outputs.
- Wire authenticated run/progress/result APIs and a Mechanics replay UI that renders stored engine output without recomputing decisions.
- Run exact-head Rust formatting/check/clippy/tests and Python parity/tests; report actual command output and unresolved source/data limitations.

## Blocking decisions

- B-001 in `docs/state-paced-engine/BLOCKERS.md` requires authorization of a historical source before real historical downloads/imports. No real-source ingestion is performed by this audit.
- The current V1 session/backtest path is still seven-dimensional. The agreed target is a provider- and instrument-discovered variable set with dynamic vector dimensions; no fixed variable count is required. The new adaptive module is foundational only and does not yet prove live/backtest integration.


## Adaptive Mechanics implementation progress

The backend now has a separate `adaptive_mechanics` module with provider-capability/instrument intersection schema discovery, deterministic schema fingerprints, variable-sized attention matrices, and pairwise online covariance/correlation learning that tolerates missing feature coordinates. The authenticated preview endpoint is `POST /internal/mechanics/adaptive/discover`. The authenticated online-window endpoint is `POST /internal/mechanics/adaptive/observe`: it evaluates a completed window against prior learned relationships, then updates and persists compact relationship statistics in MongoDB. The existing `GET /internal/mechanics/profiles` response advertises the adaptive schema contract while retaining V1 seven-force profile data for compatibility. Raw market rows are not persisted by the adaptive learner.

This is deliberately not described as complete live adaptation. Provider adapters do not yet populate authoritative capability manifests for every venue, and the live Mechanics and backtest runners still call the legacy fixed-dimension V1 decision path. The adaptive observer enforces five-minute windows and a 60-minute learning-only warm-up, persists per-owner/instrument/schema sufficient statistics in MongoDB, and uses a unique index plus optimistic checkpoint revisions to reject concurrent lost updates. The next integration work is to replace the V1 split with this versioned adaptive session contract shared by live ingestion and backtest replay. Do not silently convert existing V1 checkpoints or manufacture missing feature values.


## Adaptive Vector Engine hooked into provider-backed backtests

Provider-backed Forex, Stocks, and Derivatives replays now initialize an adaptive schema and learner per instrument. The schema is built from the market profile intersected with the features the current rolling-state adapter can actually produce: Forex and Stocks currently use three supported coordinates each; Derivatives currently use four. Macro, options-chain, and futures-carry coordinates are deliberately excluded until their causal data adapters exist.

At each five-minute decision boundary, the runner builds the current as-of snapshot, evaluates it against relationship state from earlier boundaries, and only then updates the learner with that snapshot. Empty feature windows remain neutral and do not advance learner history. The adaptive decision is authoritative for provider-backed backtest actions and is returned in both `adaptive_mechanics` and `vector_trace`; the old seven-force runner remains only for synthetic/legacy compatibility. The adaptive vector blends prior learned means at 20% with the current snapshot at 80%, after a 60-minute learning-only warm-up. The run metadata records the schema fingerprint, selected variable keys, weights and learning observation count.

An end-to-end provider-mode fixture test now exercises this path. Web and mobile Mechanics replay now prefer the adaptive trace over the legacy seven-variable profile, render the discovered variable count and build the vector network using the returned matrix dimensions. This integration is not a claim that the full backtest is finished. The provider stream handlers already pass the resulting state-paced decisions into `replay_with_state_paced_decisions` / `replay_with_state_paced_decisions_with_policy`, which produce simulated fills, equity, PnL, fees, slippage and drawdown; they do not submit live orders. The lower-level window runner itself remains decisions-only, and execution assumptions vary by provider. Known simulator gaps include resting-book depth/queue position, full leverage and maintenance-margin/liquidation modeling, and provider-specific contract settlement; walk-forward evaluation and the complete requested metrics/reporting remain separate work. Historical source availability and authorization still vary by provider. Existing feature gaps are surfaced by excluding unsupported coordinates rather than fabricating values.
