# MongoDB retention policy

This policy distinguishes disposable market evidence from durable learning, paper-trading,
and financial state. TTL deletion is asynchronous; a TTL index makes documents eligible
for deletion but does not synchronously erase them at the configured age.

## Automatic expiry

| Collection | Retention | Expiry field | Reason |
|---|---:|---|---|
| `market_vectors` | 24 hours | `stored_at` (BSON DateTime) | High-volume, replayable market-feature snapshots. |
| `market_signal_history` | 10 minutes | `created_at` (BSON DateTime) | Short-lived immutable signal evidence used during the Archive opportunity window. |
| `email_verification_codes` | At `expires_at` | `expires_at` (BSON DateTime) | One-time verification secrets must not outlive their explicit expiry. |

The market-vector writer must persist `stored_at` as a BSON DateTime. The model's
`available_at_ms` is an integer event-availability timestamp and is not a valid MongoDB
TTL key. `market_vector_document` is the single serialization path that adds the TTL
field; its unit test verifies the BSON type and millisecond value.

## Bounded or replace-in-place state (no TTL)

| Collection | Lifecycle | Why it is not TTL data |
|---|---|---|
| `market_signal_snapshots` | One latest snapshot per canonical instrument and strategy | Current signal state; overwritten by identity. |
| `market_provider_worker_leases` | One row per `worker_key`, renewed/reclaimed by lease logic | Active lease state must survive while valid; expiry is stored as integer milliseconds and stale leases are reclaimed by worker logic. |
| `scanner_controls` | One row per owner | Durable desired state and control-plane recovery. |
| `market_instrument_definitions` | Canonical provider instrument catalogue | Required to resolve stable instrument identity. |

Do not add TTL indexes to these collections merely because they contain a timestamp or
lease deadline. MongoDB TTL requires a BSON Date field and deleting a still-current row
can break recovery or identity guarantees.

## Durable records — preserve

These collections are intentionally retained and must not receive blanket TTL indexes:

- **Adaptive learning:** `instrument_weight_states`, `instrument_timing_outcomes`,
  `adaptive_mechanics_runtime_states`, `adaptive_directional_outcomes`,
  `adaptive_edge_observations`, `adaptive_edge_lifecycle_events`,
  `adaptive_vector_hierarchy_checkpoints`, and `session_checkpoints`.
- **Poke / paper trading:** `paper_sessions`, `paper_session_decisions`,
  `paper_session_adaptive_events`, `paper_session_runs`, `paper_session_trades`,
  and `operating_cycles`. These are required for lifecycle recovery, auditability,
  adaptive outcome maturation, and simulated-ledger history.
- **Live execution and financial records:** `live_orders`, `orders`, `positions`,
  `broker_execution_events`, `broker_position_operations`,
  `live_position_timing_associations`, `live_timing_exit_instructions`,
  `qoin_payment_transactions`, and `qoin_wallets`.
- **Owner configuration and audit evidence:** broker connections/accounts, user plans,
  trading controls, portfolio risk approvals, opportunity validation evidence,
  notifications, and relation/settlement ledgers.

Durable records may later receive an explicit archival, partitioning, or export policy,
but must not be deleted by a generic one-day cleanup job. In particular, never TTL open
orders, open positions, unsettled paper sessions, worker checkpoints, or matured learning
outcomes.

## Operational notes

1. MongoDB's TTL monitor deletes expired documents asynchronously; the configured age is
   not a hard real-time deletion deadline.
2. Existing market-vector documents without a BSON DateTime `stored_at` value are not
   expired by the 24-hour index. The current writer now always supplies the field; inspect
   legacy documents separately before any manual cleanup.
3. TTL indexes do not reduce storage immediately after deployment. Monitor document counts
   and storage after the TTL monitor has processed eligible documents.
4. Do not add a TTL index to `market_events` or other event/ledger collections until the
   active write path, timestamp type, replay requirements, and retention contract are
   verified. A millisecond integer timestamp alone is not TTL-compatible.
