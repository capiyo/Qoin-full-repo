# MongoDB write allowlist — master

**Audit date:** 2026-12-27  
**Authority:** current `master` source and root `render.yaml`  
**Policy:** MongoDB remains authoritative for application, identity, financial, order, and compact state-paced records. This document does not authorize production data deletion.

## Permitted durable writes

| Record class | Current write path | Required behavior |
|---|---|---|
| Identity and accounts | `qoin_auth.rs`, `handlers/mod.rs::ensure_user_record` | Upsert user identity/profile metadata; verification codes are short-lived and expire/delete after successful verification. |
| Wallets and payments | `payments.rs` | Idempotent transaction records, atomic wallet balance reservation/application/refund, and provider reconciliation. Never prune financial transactions or wallet ledgers. |
| Broker account references | `broker_env_api.rs::provision_broker_account` | Persist an allowlisted broker subaccount only after the user exists and the backend account allowlist passes. |
| Orders and reconciliation | `handlers/mod.rs::submit_live_order`, `reconcile_live_order` | Persist idempotent order intent and broker receipts/status transitions. Do not delete order or execution history. |
| Trading control | `routes/mod.rs` startup and `handlers/mod.rs::set_trading_enabled` | Initialize the kill switch disabled; persist explicit operator control changes. |
| User application settings | `handlers/mod.rs`, `notifications.rs` | Persist algorithm selections, user preferences, notifications, investment plans, operating-cycle state, and one compact active paper-session document per user. |
| Strategy configuration | `routes/mod.rs` baseline seed and `handlers/mod.rs::put_strategy` | Keep one validated strategy configuration record; this is configuration, not a market-event archive. |
| State-paced checkpoints | `state_paced.rs::save_session_checkpoint` | One atomic upsert per active session, bounded by active-session limits and checkpoint TTL. Explicit deletion is limited to normal session cleanup. |
| State-paced decisions | `state_paced.rs::persist_decision_once` | Deterministic `decision_id`, unique index, insert-once upsert. Persist only completed decision boundaries and required audit history. |
| Instrument worker checkpoints | `instrument_workers.rs::persist_worker_state` | One compact snapshot per exact owner/broker/account/instrument key; persist bounded provider-activity cursors, typed timing learner state, causally anchored predictions/outcomes, engine metadata and scanner lifecycle. Schema/fencing metadata must match; restore only the exact matching key. Never store raw quote/tick payloads. |
| Adaptive learner checkpoints | `handlers/mod.rs` completed-window Mechanics pipeline | Persist instrument/venue/schema-scoped compact relationship learner and edge lifecycle state only after usable feature evidence is accepted; optimistic revision checks prevent stale overwrites. Per-tick evaluation is read-only and cache-backed; never persist raw ticks or rolling snapshots. |
| Adaptive edge observations | `handlers/mod.rs` edge lifecycle observation upsert | Persist compact edge identity and lifecycle evidence only: instrument, venue, schema/model version, relationship fingerprint, direction, edge generation and event-time watermark. No raw market events or execution authorization. |
| Adaptive timing prediction outbox | `handlers/mod.rs` Mechanics event pipeline, `instrument_workers.rs::persist_timing_prediction_draft`, `instrument_workers.rs::drain_pending_timing_drafts` | Persist the typed Mechanics prediction before delivery, keyed by schema version 3, exact owner/broker/account/instrument, model, edge generation and decision ID. Deliver only when the owning worker reports the exact completed activity-bar sequence and timestamp. Provisional spread-only cost samples are marked unverified and cannot validate an edge or authorize entry; only verified-cost outcomes contribute to validation/CUSUM. Keep pending on worker unavailability; acknowledge idempotently after checkpoint delivery. No raw market events or execution authorization. Resolved records expire after 30 days; pending records do not expire. |
| State-paced positions | `state_paced.rs::persist_position_state` | Insert open positions once; close only by conditional open-to-closed update. Preserve exit evidence and realized PnL. |
| Backtest metadata | `state_paced_backtest.rs::persist_backtest_run_once` | Persist compact run identity, source hash, config and aggregate metrics only. Bounded retention may delete expired `backtest_runs` metadata; it must never touch financial records or detailed source data. |

The Rust Axum service owns these writes. The C++ Drogon service is an HTTP/WebSocket proxy and has no direct MongoDB write implementation.

## Explicitly disabled or dormant writers

The following code is not part of the active persistence allowlist:

| Legacy data | Code path / guard | Current status |
|---|---|---|
| Market backfill job records | Legacy handlers using `market_backfill_jobs` | No active route or worker is registered. Historical backfill workers are not started by `routes/mod.rs`. |
| Legacy asynchronous backtest jobs | `backtest_jobs.rs`; `QOIN_LEGACY_BACKTEST_JOBS_ENABLED` | Flag is `false`; start and control paths fail closed; no route is registered and current web/mobile clients have no callers. This module uses the retired replay path and must not be re-exposed. |
| V1 set-relation ledger | `persist_set_ledger_records`, correction proposal and adaptive snapshot persistence; `QOIN_SET_RELATION_LEDGER_WRITES_ENABLED` | Flag is `false`; writers fail closed. |
| V2 relationship/evidence ledger | `v2_relationships.rs`; `QOIN_V2_RELATIONSHIP_LEDGER_WRITES_ENABLED` | Flag is `false`; writers fail closed and are not registered as active routes. |
| Dataset manifest creation | `create_dataset_manifest`; `QOIN_DATASET_MANIFEST_WRITES_ENABLED` | Flag is `false`; the active dataset route is read-only listing. |
| Research experiment archives | `persist_research_experiment`, `persist_user_research_experiment`; `QOIN_RESEARCH_EXPERIMENT_PERSISTENCE_ENABLED` | Flag is `false`; no active route is registered. |
| Legacy broker fanout records | `broker_fanout.rs` | No current route or call site; not an active writer. |
| Legacy market vector/state stores | `QOIN_LEGACY_MARKET_VECTOR_STORE_ENABLED`, `QOIN_LEGACY_MARKET_STATE_STORE_ENABLED` | Both are `false`; current source exposes state/vector diagnostics as reads and has no active writer for these collections. |
| Legacy paper archive reads | `QOIN_LEGACY_PAPER_SESSION_ARCHIVE_READS_ENABLED` | `false`; detailed archive reads are disabled. `archive_paper_session` is a no-op; current paper-session state is stored compactly in `paper_sessions`. |

Every legacy opt-in gate uses explicit truthy values only; missing, empty, or unrecognized values are disabled. The Render Blueprint sets the above writer flags to `false`.

## Retained collections and intended access

- `qoin_users`, `email_verification_codes`, `qoin_wallets`, `qoin_payment_transactions`, `broker_accounts`, `live_orders`, `notifications`: identity, financial, broker-account, order and user-facing records; preserve.
- `operating_cycles`, `paper_sessions`, `user_investment_plans`, `user_algorithm_selections`, `edge_strategy`, `trading_controls`: compact application configuration/state; preserve.
- `session_checkpoints`, `decisions`, `positions`, `backtest_runs`: active state-paced durable records; preserve, with only the documented checkpoint TTL and compact backtest metadata retention.
- `adaptive_edge_observations`: compact edge/model/relationship lifecycle evidence only; it is not a raw market-event archive and does not authorize execution.
- `adaptive_timing_prediction_outbox`: compact server-side Mechanics-to-worker delivery metadata only; pending records are retained until delivered or rejected, and resolved records expire after 30 days. No raw quote/tick data or financial ledger data is stored here.
- `market_events`: retained as a read-only historical replay source for state-paced Mongo backtests and research diagnostics. Live `/internal/events` ingestion does not append raw events.
- `market_vectors`, `market_states`: retained for read-only state/vector diagnostics and compatibility; no active write path was found in the current master source.
- `market_dataset_manifests`: retained for read-only dataset selection; creation is disabled.
- `paper_session_runs`, `paper_session_decisions`, `paper_session_trades`: retained for historical compatibility; current code does not append detailed session archives.
- `research_experiments`, `market_backfill_jobs`, `backtest_jobs`, `set_relation_ledger`, `relationship_ledger`: legacy collections retained untouched; current writers are disabled or unreachable. Do not drop or bulk-delete them as part of this code migration.
- `trade_decisions`: not a current master write target; state-paced durable decisions use `decisions`. Do not infer that the legacy collection should be deleted.

## Ingestion and backtest invariants

1. Live provider adapters normalize events and submit them to the bounded in-memory state-paced session runner.
2. Live ingestion persists neither raw market events nor intermediate market vectors/rolling snapshots.
3. Checkpoints are compact recoverable state; decisions and positions are idempotent durable records.
4. Mongo historical replay reads `market_events`; synthetic replay uses isolated fixtures. Both call `run_state_paced_backtest` in `state_paced_backtest.rs`.
5. Backtests persist only compact `backtest_runs` metadata. They never invoke live order submission.
6. No production collection or document deletion is authorized by this allowlist.
7. Adaptive timing handoffs are persisted before worker delivery. A draft is attached only to the exact worker activity-bar watermark; stale drafts are rejected rather than retimed. Resolved outbox metadata has a documented 30-day TTL; pending drafts are never TTL-deleted.
