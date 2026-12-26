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
