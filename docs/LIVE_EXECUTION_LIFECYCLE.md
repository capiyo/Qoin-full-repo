# Qoin persistent Live execution lifecycle

## Separate scanner and Live authority

Scanner Start is a discovery request. It stores `desired_state=running`, enables scanner discovery, and explicitly stores `execution_enabled=false`, `execution_mode=disabled`, and `live_session_state=inactive`. Scanner Start cannot activate Live.

The scanner worker lease is fenced by owner, generation, lease owner and lease expiry. It no longer requires Live execution flags to claim, heartbeat or promote research opportunities.

Live activation is a separate authenticated server-side action. It validates the saved Live account selection, verified healthy trading-enabled accounts, ownership, trading preferences and owner trading controls. It sets `live_session_state=active`, `execution_enabled=true` and `execution_mode=live`. The Live session can be activated while the scanner is already running.

Pausing/stopping Live changes the Live session state and disables order dispatch without changing the scanner's desired state. Stopping the scanner disables Live dispatch as a safety measure and stops new discovery work. Existing positions must remain under broker-side protective orders and the independent position-risk/reconciliation services.

## Dispatch gate

Before state-paced decisions are considered for broker dispatch, the worker reads the durable owner control and requires all of:
- `desired_state=running`
- `live_session_state=active`
- `execution_enabled=true`
- `execution_mode=live`

A MongoDB read error, missing field or stale/inactive session fails closed. A scanner lease alone is never authorization.

## Persistence and disconnect behavior

The server-side owner control and worker lease are stored in MongoDB. The browser/mobile client is not the session owner and a client disconnect does not itself stop the backend worker. Recovery is based on lease expiry and generation fencing.

## Remaining integration work

This separation corrects the Scanner Start / Live authorization coupling. It does not, by itself, complete the requested persistent Live opportunity queue, timing-instruction lifecycle, order/fill/partial-fill reconciliation, or end-to-end mobile/web Archive push updates. Those integrations must be completed and independently verified before production-live completion is claimed.

## Separate account scopes and instruction evidence

The scanner's market-data account selection is independent of the Live trading account selection. Scanner Start stores the market-data broker/account keys separately and leaves the Live account list empty. Live Start supplies the exact owner-authorized trading accounts without overwriting the market-data selection.

`instrument_pipeline.rs` also defines position-bound Live instruction persistence, deterministic owner/account/instrument/opportunity/strategy execution identities, provider-submission acknowledgement, broker-confirmation-only completion and append-only timing outcome evidence. Position-management instructions require an exact position identity. These are durable contracts and persistence primitives; they are not yet wired as the sole entry/exit dispatcher or the full broker fill/partial-fill reconciliation path.

Scanner Start may retain an optional verified `live_trading` account selection for owner-specific validation, while still persisting Live as inactive/disabled. Without such accounts, market discovery continues but account-specific validation and Archive approval remain pending. The Live session endpoint is the only path that activates the execution scope.
