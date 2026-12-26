# Qoin instrument engine lifecycle

## Ownership model

The global market supervisor owns catalogue discovery and canonical instrument registration. A child scanner identity is stable across restarts and is scoped by provider plus canonical instrument. Provider-specific symbol mappings remain attached to the canonical instrument; equal native symbols on different venues are not interchangeable.

Each instrument's adaptive state must be keyed by canonical instrument, venue, feature-schema fingerprint and model version. Account ownership is not part of shared market intelligence. Account eligibility, costs, risk and permissions are evaluated separately for each owner/account.

## Existing implementation

- `scanner_hierarchy.rs` reconciles the global supervisor, market managers and instrument child records in MongoDB.
- Child leases use a monotonically increasing generation, owner identity and expiry. A stale worker cannot heartbeat a newer generation.
- Provider catalogues and public feed ingestion normalize events into the existing canonical market ingestion handler.
- `state_paced.rs` owns the existing rolling state and adaptive calculation machinery. `adaptive_mechanics.rs` owns adaptive relationship/edge timing intelligence.
- The worker uses bounded concurrency and provider catalogue rate controls.
- MongoDB is authoritative. The child identity and checkpoint are durable; rolling high-frequency calculation state remains in memory until checkpointed.

## Durable engine-to-scanner contract

`instrument_pipeline.rs` defines the versioned `InstrumentEngineEvent` contract and MongoDB outbox primitives. Engine events carry canonical and provider instrument identity, engine/model versions, market timestamps, directional/vector/edge evidence and an explicit timing contract.

The outbox is inserted before delivery. Event IDs are unique. Claiming uses atomic MongoDB leases and increments a fencing generation. Acknowledgement requires the same worker, generation and unexpired lease. Retry is durable. The Archive identity is unique so an event replay cannot create a second opportunity.

The pipeline indexes are initialized by the global scanner supervisor at startup.

## Safety boundaries

A child scanner lease grants market discovery/validation authority only. It does not grant order authority. The owner scanner worker can continue scanning while Live is disabled. The state-paced order-dispatch pass independently checks the owner's `live_session_state=active`, `execution_enabled=true`, `execution_mode=live` and running desired state. Missing or unavailable authorization fails closed.

## Integration status

The durable event schema, outbox persistence/claim/ack/retry primitives, Archive record contract, timing validation and startup indexes are implemented. The current provider ingestion and signal-snapshot flow has not yet been converted end-to-end to publish every engine decision through this outbox. The existing owner-scoped scanner opportunity promotion remains the active Archive path. Do not describe the durable outbox as fully connected until the engine publisher, child consumer, Archive event publisher and frontend subscription are connected and covered by integration evidence.

## Archive delivery

Owner opportunity promotion persists an idempotent `archive_event_outbox` record and emits a privacy-safe websocket invalidation. Web and React Native Archive views react to the event by refetching the authenticated owner-scoped opportunity endpoint. Opportunity data itself is never broadcast to other users. The durable event record is retained for recovery; the current client fallback remains periodic authenticated refresh.
