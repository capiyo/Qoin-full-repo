# Qoin scanner and Live recovery operations

## Global instrument supervisor

The global supervisor initializes scanner and instrument-pipeline indexes before catalogue reconciliation and child worker startup. If MongoDB index creation fails, startup retries rather than marking the supervisor healthy. Child identity is deterministic by provider and canonical instrument. Worker leases carry owner, expiry and generation fencing.

## Recovery sequence

1. Restore MongoDB connectivity and confirm the scanner/pipeline collections and indexes are available.
2. Allow the global supervisor to reconcile canonical catalogue instruments and recreate/reactivate eligible child records.
3. A child with an expired lease can be reclaimed. Every claim increments its generation; old workers must fail heartbeat/ack checks.
4. Provider failures are retried with bounded backoff and provider-specific request controls. A worker must not fabricate a quote or use a stale event as a current signal.
5. Owner scanner controls are recovered from MongoDB. The browser/mobile connection is not the session authority.
6. If Live is inactive, scanner discovery may continue, but the dispatch pass fails closed. Live activation must be separately authorized.
7. On uncertain broker submission, reconcile by provider request/order identity before retrying. A timeout is not proof of failure.
8. Position-management completion requires provider execution identity and reconciliation status; local instruction creation or submission is not a confirmed exit.

## Outbox operations

The instrument engine outbox uses unique event IDs, atomic leases, monotonically increasing lease generations, retry state and dead-letter state after the bounded retry count. Archive opportunity identity and Archive update event identity are unique. Do not delete undelivered, dead-lettered, timing-outcome, execution or audit evidence during routine cleanup.

## Important current boundary

The durable instrument engine outbox, timing contract, Live instruction store and timing outcome store have indexes and persistence primitives. The current provider signal-snapshot flow still needs a production engine publisher and instrument child consumer for the outbox. Timing outcomes are stored but not yet used by a causal online calibration updater. Live instructions are modeled but are not yet the sole central position-management dispatch path. Do not treat these recovery primitives as evidence that the full lifecycle is complete.
