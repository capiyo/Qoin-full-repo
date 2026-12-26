# Qoin scanner, Archive and Live API contracts

All public routes are exposed through the authenticated Drogon gateway under `/api/v1`. Axum internal route names are shown in parentheses for source tracing. Requests that change owner state require the Qoin identity/session headers used by the existing authenticated API client.

## Scanner discovery

- `GET /api/v1/scanner` (`/internal/scanner`): owner-scoped scanner status and lease telemetry.
- `POST /api/v1/scanner/start` (`/internal/scanner/start`): starts discovery only. The request body is empty. Requires saved scanner preferences and an explicit `market_data` purpose selection. It does not activate Live and persists `execution_enabled=false`, `execution_mode=disabled`, `live_session_state=inactive`.
- `POST /api/v1/scanner/stop` (`/internal/scanner/stop`): stops discovery and disables new Live dispatch. Existing positions are not force-closed.
- `GET /api/v1/scanner/opportunities` (`/internal/scanner/opportunities`): returns only fresh owner-scoped opportunities with verified costs/risk and immutable source evidence. Timing fields currently expose `adaptive_temporal_estimate`, `entry_timing_state`, `exit_timing_state` and `live_timing_eligible`. A missing full entry/exit contract remains pending and is not executable.
- `GET /api/v1/scanner/global` (`/internal/scanner/global`): global instrument child coverage and health.

## Live session

- `GET /api/v1/trading/sessions` (`/internal/trading/sessions`): owner-scoped durable Live session/control state.
- `POST /api/v1/trading/sessions` (`/internal/trading/sessions`): separately activates Live after verifying the exact selected `live_trading` accounts, ownership, provider health, trading permission, preferences and owner controls. Request fields: `selected_broker_ids`, `selected_instruments`, optional `selected_account_ids`, optional `scanner_instrument_scope`.
- `POST /api/v1/trading/sessions/command` (`/internal/trading/sessions/command`): accepts `pause`, `resume`, `stop` or `emergency_stop`. Live state is stored separately from scanner desired state; stopping Live does not stop discovery.

The state-paced dispatch worker independently requires `desired_state=running`, `live_session_state=active`, `execution_enabled=true` and `execution_mode=live`. Scanner lease ownership does not satisfy this gate.

## Read-only stream

`/api/v1/stream` forwards read-only market events and the privacy-safe `archive.opportunity.updated` invalidation. The invalidation contains no owner/account data. Web and React Native clients refetch the authenticated owner opportunity endpoint after receiving it. MongoDB remains authoritative.

## Internal persistence contracts

`instrument_pipeline.rs` defines versioned engine events, timing evidence, durable outbox delivery, validated Archive records, position-bound Live instructions, broker submission/confirmation transitions, deterministic execution identity and causal timing outcome records. These contracts currently have no standalone public route. They are backend persistence primitives and must not be represented as a public broker execution API.

Scanner Start requires the `market_data` purpose selection. If an eligible `live_trading` purpose selection is also configured, its broker/account keys are stored separately and used only for owner-specific cost/risk validation and Archive promotion. It does not enable Live dispatch. The explicit Live session endpoint revalidates and activates that separate execution scope.
