# Phase 1 — Types and storage contracts

## Changes

- Added the state-paced schema module at backend/rust-axum/src/state_paced.rs and registered it from the service entry point.
- Added dimension-parameterized window summaries, a bounded 12-window ring, in-progress accumulator checkpoint shape, session state, compact decision/position records, session checkpoint, backtest-run record, exit/data-mode enums, and validated retention/learning configuration defaults.
- The V1 summary alias is dimension 7. The contract carries an explicit dimension count and validates both the mean vector and row-major D×D co-moment matrix dimensions.
- Added unit tests for ring bounds/validity counting and configuration defaults/validation.
- No MongoDB collections, indexes, documents, or real account data were accessed or modified. Index requirements are specified in the design note; physical index creation is deferred until the storage initialization phase can enforce idempotent index creation safely.

## Storage contract and dispositions

| Collection/data | Disposition | Contract |
|---|---|---|
| users, auth references, wallets, ledger, payments, broker accounts, orders/fills, live_orders, broker_fanout, execution/risk audit, trading_controls, user_algorithm_selections, edge_strategy, user_investment_plans | KEEP | Financial, identity, authorization, and execution records remain authoritative and preserve existing conditional updates/idempotency. |
| decisions | KEEP | One compact record per actual decision; deterministic decision_id and unique index. |
| positions | KEEP | One mutable open-position record; closed record retains entry/exit snapshots, exit reason, and realized PnL. |
| session_checkpoints | BOUNDED | One upsert per active session; unique session_id and TTL on expires_at; explicitly removed at normal session end. |
| backtest_runs | BOUNDED | Aggregate-only records; unique run_id; configurable last-N retention (default 100). No raw slices or per-simulation rows. |
| notifications | BOUNDED | Expiry/retention metadata and TTL; no unbounded notification history. |
| email_verification_codes | BOUNDED | Preserve the existing TTL and verification semantics. |
| operating_cycles | BOUNDED | Upsert current cycle state; no append-only per-event child records. |
| paper_sessions | BOUNDED | Upsert current session state only. |
| paper_session_runs | REMOVED from Mongo as a run/event log | Detailed runs move to machine-local research archives; Mongo may retain only a bounded aggregate summary within paper_sessions. |
| paper_session_decisions, paper_session_trades | REMOVED from Mongo | Detailed simulation outputs move to local archive files; no per-event child collections. |
| market_dataset_manifests | REMOVED from Mongo write path | Dataset manifests and hashes live with the local research archive; no full dataset or manifest warehouse in Mongo. |
| set_relation_ledger | BOUNDED audit exception | Keep correction/audit records for traceability, but cap/retain by explicit policy; never use it as a market-event/vector replay source. |
| market_events, market_states, market_vectors, per-event trade_decisions | REMOVED from ongoing writes | No ticks, candles, raw events, per-tick/per-window vectors, or intermediate attention state in Mongo. |
| research_experiments | REMOVED as a large-payload store | Full experiment payloads/results move to local archive; only bounded aggregate run metadata may be retained in backtest_runs. |

## Index and retention contract

- decisions: unique decision_id; query index on session_id + window_end_ms.
- positions: unique position_id; query index on session_id + status.
- session_checkpoints: unique session_id; TTL index on expires_at.
- backtest_runs: unique run_id; query/retention index on created_at_ms.
- notifications and email_verification_codes: preserve/add TTL only where expiry fields and existing semantics are verified.
- operating_cycles, paper_sessions, and set_relation_ledger indexes must match observed query filters; no speculative indexes or index drops.
- These are schema requirements, not executed index operations. No populated collection index changes were attempted.

## Adaptive learner mapping

The existing adaptive learner is a separate 13-coordinate V2 relationship model. The seven V1 engine coordinates remain authoritative and distinct. Shared semantic labels include order-flow imbalance, funding pressure, open-interest change, liquidation pressure, and basis; even these require explicit unit/normalization checks before adapting values. V1 liquidity imbalance is not silently equated with V2 liquidity concentration, and V1 volatility is not silently equated with V2 realized volatility. The V2-only correlation, covariance, beta, breakdown, relative-strength, and regime-stress coordinates remain V2-only. The existing adaptive defaults are 0.80 live / 0.20 learned with learned influence disabled unless its existing validation gates enable it; this phase does not enable learned influence or alter either engine's math.

## Verification

- The original Phase 1 implementation was reviewed at source level; its contract tests were not run at that time.
- Subsequent verification at code commit `91ea059755e40d983569e95fbb31cc3e8b0097bb`: Rust workspace run `48596853299` passed the state-paced module formatter, `cargo clippy --workspace --all-targets`, and `cargo test --workspace`.
- Vector-engine quality run `48596853317` passed vector-engine formatting, all-feature tests, and Clippy with warnings denied. Full-repository `cargo fmt --all -- --check` was not run.
- Axum–Drogon integration run `48596853275` passed against an ephemeral MongoDB container. New collection indexes and checkpoint/decision persistence were exercised without touching a production database.

## Remaining

- Phase 1 contracts are implemented and build/test verified. Physical indexes were added in the later startup/storage work; no existing populated collection indexes were dropped or modified.
- No Phase 1-specific implementation remains outstanding.
