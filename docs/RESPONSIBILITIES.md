# Service responsibilities

- **Axum (Rust)** owns event validation, state estimation, causal feature work, the vector/attention engine, strategy-map validation, signal decisions, and all MongoDB persistence.
- **Drogon (C++)** is the public HTTP gateway and forwards requests to Axum. It must not calculate features, alter model decisions, train weights, or send exchange orders.
- **MongoDB** stores raw events (`market_events`), state snapshots (`market_states`), vector decisions (`trade_decisions`), and the versioned active edge strategy (`edge_strategy`).
- **Edge strategy map** is the versioned configuration object with named bullish/bearish weights, feature scales, attention scale, angular/magnitude thresholds, and spread gate. Axum loads and validates it on startup. Strategy updates are persisted before becoming active. Each decision records the map version.
- **Poke** consumes live market observations through the server-side simulated ledger. Its outcomes are the primary evidence source for adaptive validation; historical deterministic replay remains internal debugging, recovery and parity infrastructure and cannot validate an edge. Poke discoveries may be promoted only through versioned, evidence-backed eligibility checks; they never mutate Live learner state implicitly.
- **Execution** is intentionally not wired into the signal path. Any future execution service must pass a separate risk gate and remain disabled pending human approval.
