# MongoDB write allowlist

This document describes the active write policy in the Rust/Axum service. It is an implementation inventory, not permission to delete existing production records.

## Allowed durable writes

| Collection | Purpose | Write behavior |
|---|---|---|
| `qoin_users` | User identity, profile, preferences, login timestamps | User-scoped upserts/updates |
| `email_verification_codes` | Short-lived authentication challenges | Upsert and delete after verification; expiry index |
| `qoin_wallets` | Wallet balances and transaction idempotency markers | Conditional balance increments/reservations/refunds |
| `qoin_payment_transactions` | M-Pesa deposits and withdrawals | Durable transaction insert and status/reconciliation updates |
| `broker_accounts` | User-authorized broker account records | Account insert and owner/account uniqueness |
| `live_orders` | Order submission and broker reconciliation evidence | Idempotent order insert and status updates |
| `trading_controls` | Execution kill switch | Single control-document upsert |
| `user_algorithm_selections` | User's selected algorithm per instrument | Owner/instrument upsert |
| `user_investment_plans` | User investment-plan settings | One owner-scoped upsert |
| `notifications` | User-visible notification history and read state | Idempotent event upsert, read-state updates, internal notification inserts |
| `operating_cycles` | Compact active operating-cycle state | One active state document per owner, overwritten by upsert |
| `paper_sessions` | Compact active paper-session state | One active state document per owner, overwritten by upsert |
| `edge_strategy` | Global compatibility strategy configuration | Seed once; controlled strategy update |
| `session_checkpoints` | Resumable state-paced session state | One TTL-bounded checkpoint per session; periodic upserts are throttled to 30 seconds, with immediate writes at decision/position transitions |
| `decisions` | Durable state-paced decision history | Insert-once/idempotent decision records, normally at completed windows or position exits |
| `positions` | State-paced position lifecycle | Insert once on open; conditional update on close |
| `backtest_runs` | Compact state-paced backtest metadata | Insert-once run metadata with retention cleanup |
| `mt5_order_idempotency` | Durable MT5 broker-order reservation and idempotency ledger | Unique client-order reservation before `order_send`; majority+journal writes and conditional status updates |
| `mt5_order_idempotency_meta` | One-time MT5 legacy-journal cutover marker | Single migration-completion marker; bridge fails closed until import or explicit empty confirmation |

### State-paced write guarantees

- Live events enter `/internal/events` and update bounded in-memory rolling state.
- Raw live events are not appended to MongoDB.
- Intermediate vectors and per-tick attention matrices are not persisted.
- The active session checkpoint is a single compact document per session, not an event archive; ordinary ticks update it at most every 30 seconds, while decision/position transitions checkpoint immediately.
- Decision records are persisted at decision boundaries, not for every market tick.
- Position records are persisted on open/close. Per-event risk checks use the current event price or the rolling price in the compact session checkpoint; the former per-tick `last_mark_price` writer has been removed.
- Backtest outputs use the shared state-paced runner; MongoDB retains bounded run metadata rather than a second full event archive.
- Operating-cycle and paper-session records are compact current-state upserts, not per-event history collections.

## Legacy writers: disabled unless explicitly opted in

The following writers are guarded in code by `legacy_write_guards::explicitly_enabled`. Missing, empty, false, or unrecognized values are disabled.

| Legacy data | Required opt-in | Production setting |
|---|---|---|
| Set-theoretic relationship/evidence ledger and adaptive snapshots | `QOIN_SET_RELATION_LEDGER_WRITES_ENABLED=true` | `false` |
| V2 relationship discovery/event ledger | `QOIN_V2_RELATIONSHIP_LEDGER_WRITES_ENABLED=true` | `false` |
| Binance historical event/funding/open-interest imports and backfill jobs | `QOIN_BINANCE_HISTORICAL_BACKFILL_ENABLED=true` | `false` |
| MT5 historical tick imports | `QOIN_MT5_HISTORICAL_BACKFILL_ENABLED=true` | `false` |
| Exness historical tick-file imports | `QOIN_EXNESS_HISTORICAL_TICK_IMPORT_ENABLED=true` | `false` |
| Dataset manifest persistence | `QOIN_DATASET_MANIFEST_WRITES_ENABLED=true` | `false` |
| Research experiment persistence | `QOIN_RESEARCH_EXPERIMENT_PERSISTENCE_ENABLED=true` | `false` |
| Legacy asynchronous backtest jobs | `QOIN_LEGACY_BACKTEST_JOBS_ENABLED=true` | `false` |

These legacy features may read explicitly historical source records where required, but their write paths must remain disabled in production unless separately reviewed and intentionally enabled.

Legacy paper-session archive reads are separately disabled by `QOIN_LEGACY_PAPER_SESSION_ARCHIVE_READS_ENABLED=false`; the history and run endpoints return empty collections unless explicitly enabled. The compact active `paper_sessions` record remains available.

## Legacy collections with no active writer in the audited paths

The following collection handles may remain for compatibility or historical reads. A handle is not evidence of an active write:

- `market_events` — read-only historical replay source in normal production operation; historical import writers are separately gated above and the old backfill routes are not registered.
- `market_vectors` and `market_states` — no active writer in the audited Rust/C++/Python paths.
- `trade_decisions` — legacy decision history retained in MongoDB; the active service no longer opens a collection handle or reads/writes it. The algorithm-decision API reads state-paced `decisions` instead.
- `market_backfill_jobs` and `backtest_jobs` — retained legacy handles; backfill routes are not registered and legacy async backtest jobs are disabled by default.
- `market_dataset_manifests` and `research_experiments` — research metadata writers are disabled by their explicit opt-in guards.
- `set_relation_ledger` and `relationship_ledger_events` — legacy evidence writers are disabled by their explicit opt-in guards.
- `paper_session_runs`, `paper_session_decisions`, and `paper_session_trades` — legacy archives are read-only and their API readers are disabled by default.

Do not drop or truncate these collections as part of code deployment. Any data cleanup requires a separately reviewed, non-destructive migration that explicitly preserves financial and identity records.

## Audit rule for future changes

Any new MongoDB write must be classified before merge as one of:

1. Identity, financial, broker, order, or other necessary application record.
2. Compact state-paced checkpoint, decision, position, or bounded run metadata.
3. A reviewed, explicitly gated legacy/research write.

Raw market-event archives, per-tick vectors, repeated state snapshots, and unbounded evidence histories are not permitted in the active live pipeline.
