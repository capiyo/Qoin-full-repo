# Qoin scanner architecture

## Global discovery

The global supervisor refreshes supported public catalogues, reconciles canonical instrument definitions and provisions stable instrument child records. Child identity includes provider and canonical instrument identity. Lease expiry, worker generation and heartbeat protect against duplicate processing across supervisor replicas.

## Owner scanner

An authenticated owner scanner selects its configured brokers, instruments and eligible accounts. It refreshes account-specific catalogues and quotes, joins account symbol mappings to canonical engine signal snapshots, and validates signal freshness, data quality, spread, edge evidence, commission/slippage evidence, instrument metadata and account risk.

Shared signal snapshots are not rewritten with owner-specific validation. Validated owner opportunities are persisted with immutable source and validation evidence. Existing market-signal promotion remains research-only; it explicitly sets `execution_authorized=false`. The Live dispatcher consumes the separate state-paced decision path and now has an independent Live-session authorization gate.

## Scanner Start and Live

Scanner Start starts discovery only. It does not set Live execution flags. Live Start is a separate authenticated server-side session operation. A scanner may run with Live disabled, and a Live session may be activated while discovery is already running.

## Event-driven migration

`instrument_pipeline.rs` introduces a durable MongoDB outbox event contract, fenced claims, idempotent acknowledgements, retry state and a validated Archive record schema. Its indexes are initialized with the global scanner indexes.

The existing signal-snapshot polling/join path is still present. The new outbox is not yet the exclusive engine-to-child-scanner transport, and frontend real-time Archive delivery is not yet proven. Do not remove the existing ingestion path until the new publisher/consumer has parity and recovery coverage.

The owner-scoped scanner opportunity promotion now writes a deterministic owner-scoped `archive_event_outbox` invalidation after the opportunity upsert. It also emits a privacy-safe `archive.opportunity.updated` websocket event containing no owner/account data. The websocket forwards archive invalidations regardless of the current symbol subscription; authenticated web and React Native clients refetch their own opportunity list. The durable owner-scoped outbox is the recovery/audit record; the websocket is an invalidation signal, not the source of opportunity truth.

## Independent account purposes

Scanner discovery reads the owner's explicit `market_data` purpose selection. It does not require a live account or dealing permission. MongoDB controls persist `selected_market_data_broker_ids` and `selected_market_data_account_ids` separately from `selected_broker_ids` and `selected_account_ids`, which are populated only by Live session activation. This prevents Live account selection from silently changing market-data coverage and allows read-only accounts to support discovery.

Scanner Start now also preserves an optional, separately verified `live_trading` account selection for owner-specific cost/risk validation and Archive promotion. Those accounts do not authorize orders: Live flags remain disabled until the explicit Live session endpoint is called. If no eligible Live account is selected, discovery continues using `market_data` accounts while owner-specific opportunity approval remains pending.

## Independent instrument learning and execution state

The global supervisor coordinates discovery and capacity; it does not own or pool mutable instrument learning state.

- The global market scanner provisions one child per provider and canonical instrument. Each child has its own lease, generation, heartbeat and provider/instrument identity. Child records are durable and queued; the supervisor defaults to 32 active workers and allows a bounded configured concurrency up to 512, so thousands of instruments can be represented without spawning an unbounded task per instrument.
- The canonical state-paced market session is keyed by venue and native symbol. Adaptive Mechanics checkpoints are keyed by canonical `instrument_id`, `venue_id` and schema fingerprint. The schema fingerprint includes venue, instrument and market type.
- Each adaptive relationship learner now persists its own explicit instrument and venue identity. Observation, directional outcome training, schema migration, checkpoint restore, evidence-readiness evaluation and decision evaluation reject a learner whose identity does not match the requested instrument. Legacy checkpoints with both identity fields absent are backfilled only from their validated old schema; partially present or mismatched identities fail closed.
- Pairwise relationship statistics, directional coefficients, pending and matured outcomes, edge lifecycle evidence and temporal calibration stay inside that instrument's learner checkpoint. A schema change may migrate dimensions only within the same instrument, venue and market type.
- The auxiliary owner/account instrument-worker actors are keyed by owner, broker, account and instrument. Their checkpoint, activity cursor and any account-specific open-trade timing state are actor-local; the supervisor shares only immutable runtime configuration, bounded CPU permits and the informational signal bus. Their default capacity is 2,048 with a bounded hard cap. These actors are not the canonical instrument learner: the authoritative relationship network, directional weights, edge history and temporal calibration remain in the per-instrument Adaptive Mechanics checkpoint. Worker signals carry `execution_authorized=false` and cannot authorize orders.
- A worker signal is informational and explicitly carries `execution_authorized=false`. It does not authorize or submit an order. Live execution remains behind the separate authenticated Live-session, broker-account, risk, idempotency, protection and reconciliation gates.

This separation means EUR/USD relationship weights and edge/timing outcomes cannot be loaded into BTC/USD merely because both instruments use the same learner implementation or variable names. Shared code is intentional; mutable model state is not shared across instrument identities.
