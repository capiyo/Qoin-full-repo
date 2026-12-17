# Phase 8 — Mongo-backed state-paced backtest endpoint

**Status:** Implemented on `state-paced-engine`; production data availability and provider licensing remain separate acceptance gates.

## Request path

The web Backtest panel calls the authenticated gateway route:

`POST /api/v1/backtest/state-paced`

The Drogon gateway forwards the request to Axum:

`POST /internal/backtest/state-paced/mongo`

The handler requires a valid Qoin user session. It selects the immutable historical source by provider, venue, symbol, inclusive timestamp range, and optional exact dataset ID. The Mongo query always requires `historical_only: true`, orders by `ts_ms` then `event_id`, and reads from the existing `market_events` collection. The endpoint does not create indexes or write to this retired collection. It reads only records already preserved there; Phase 7's historical import/backfill routes and raw-event writers remain retired. Existing Exness records carry `provider=exness_public_tick_history` and `source_file_sha256`; when a dataset ID is supplied, the query matches either a future `dataset_id` field or that legacy source-file hash. Other records must already carry an exact provider field to be selectable.

Request fields:

- `provider`: exact provider identifier stored on the historical event documents.
- `dataset_id`: optional exact dataset identity; when supplied it is an additional Mongo filter.
- `symbol`, `venue`: one instrument and one venue only.
- `range_start_ms`, `range_end_ms`: required positive bounded inclusive range.
- `data_mode`: `trade_level` or `proxy`; synthetic mode is rejected.
- `max_events`: optional hard ceiling (1–1,000,000; default 250,000).

## Engine behavior

The endpoint invokes the same `run_state_paced_backtest` runner used by the synthetic fixture route, but the production route constructs `MongoHistoricalWindowSource` directly over MongoDB. It therefore uses the configured five-minute window cadence, twelve-window ring capacity, minimum observation/window quality gates, exponential half-life decay, and learning-only interval. It does not invoke a separate copy of the seven-force vector engine.

Trade-level mode is appropriate only for preserved, provenance-tagged trade feeds that actually contain positive observed size and explicit buy/sell aggressor side. It fails closed if a trade event lacks those fields, and the selected range must contain at least one trade. Quote feeds such as Exness and MT5 tick histories should use proxy mode; it accepts observed price or bid/ask quote observations and does not invent trade side, traded size, open interest, fills, or liquidity.

The source is read-only. It fetches one row beyond the requested event ceiling and fails rather than returning a silently truncated replay. Events must be historical-only, match the selected provider/symbol/venue/range, and be strictly ordered by timestamp and event ID. Optional dataset IDs are applied as exact filters.

Only compact run metadata is persisted to `backtest_runs`; raw historical events are never changed. The run is user-scoped in its configuration and fingerprint. The response contains decision traces and aggregate event/window counts, not execution fills or PnL. `execution_mode` remains `decisions_only`; no broker order route is called.

## Frontend

The web and mobile Backtest panels now have a separate “State-paced engine · Mongo historical replay” section. They expose the provider ID, optional dataset ID, observation mode and bounded range, then display the run fingerprint, model version, event/window counts and recent decision rows. Existing persisted-event execution-cost replay and walk-forward evaluation remain separate workflows. This endpoint is read-only compatibility over preserved historical rows; it does not reactivate legacy ingestion or make a new dataset available.

## Remaining acceptance gates

- Confirm a preserved historical-only Mongo dataset actually exists and uses the expected top-level `provider`, `historical_only`, `ts_ms`, `event_id`, `event_type`, and normalized event field names. If a dataset selector is used, confirm `dataset_id` or `source_file_sha256` matches exactly.
- Confirm a real licensed dataset is present for the requested provider/symbol/venue/range. The endpoint does not import data, create legacy-store indexes, or resolve provider licensing. Do not re-enable Phase 7 retired import routes.
- The Axum–Drogon integration workflow now seeds a bounded, provider-tagged
  historical-only quote fixture and calls the public `/api/v1/backtest/state-paced`
  gateway route. It asserts the proxy-mode replay result, idempotent run metadata,
  and that replay does not add raw events, market states, market vectors, or legacy
  decisions. This new test still requires a successful CI run on the current head.
- Verify the Rust workspace, Drogon gateway, web build and integration workflows on the final branch head.
- Do not treat a successful state-paced decision replay as a profitable strategy or as live broker execution.
