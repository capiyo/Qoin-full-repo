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
