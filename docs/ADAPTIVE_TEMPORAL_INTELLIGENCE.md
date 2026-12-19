# Adaptive Temporal Intelligence

## Purpose

Qoin no longer treats one hour as the universal learning or decision warm-up. The five-minute event window remains a causal processing boundary; it is not a fixed learning horizon. Temporal horizons are expressed in completed windows and estimated independently from current evidence.

## Implemented in this change set

- `AdaptiveMechanicsConfig` defaults to no elapsed-time warm-up. Directional readiness requires completed prior relationship observations and a separate temporal-evidence eligibility check.
- `AdaptiveTemporalEstimate` reports independent learning, observation, decision and edge-validity horizons, temporal confidence and uncertainty, relationship stability, opportunity maturity, edge-decay pressure, lifecycle status, dominant scale and short/developing/long scale estimates.
- The estimate uses provider-supported feature coverage, pairwise relationship stability, completed observation count and spread freshness. It does not alter the existing directional score, signal threshold, position sizing or risk policy.
- State-paced default learning delay is zero. The legacy `QOIN_STATE_PACED_LEARNING_ONLY_MS` environment override is no longer used to impose a fixed warm-up.
- The provider-backed backtest uses the same adaptive temporal estimator and records the temporal estimate inside each adaptive Mechanics decision. Synthetic compatibility fixtures remain non-executable.
- Adaptive Mechanics checkpoints store the latest temporal estimate in MongoDB. Compact, idempotent `adaptive_temporal_events` records preserve temporal estimates, action, score and event time without raw market rows.
- An owner-scoped temporal-history read endpoint is available through Axum and the Drogon gateway.
- The web Mechanics screen displays horizons, confidence, uncertainty, relationship stability, maturity and the three scale estimates from backend decision traces or persisted temporal history.

## Important interpretation

A horizon value is a count of completed causal windows, not a promise that an opportunity will last that long. The current estimator derives horizon lengths from uncertainty and relationship stability. The three scale views are derived from the same evidence state; they are not yet three independent online learners.

`edge_decay_pressure` is an instability/weak-edge pressure estimate, not a claim that a separately observed prior edge has already decayed. A real expiry transition requires an instrument-scoped prior edge identity and successive edge-strength observations.

## Remaining implementation work

This change set is a first integrated temporal slice, not a claim that every requested capability is complete:

1. Wire the same temporal controller directly into the authoritative live state-paced event processor, so live decisions always carry a temporal estimate without relying on a separate Mechanics observe request.
2. Persist instrument-scoped edge identities, prior edge strength and lifecycle transitions so expiry and invalidation are based on observed decay rather than a single-window proxy.
3. Train temporal horizon calibration from causally available historical decision outcomes using chronological walk-forward updates. Do not use completed outcomes before their availability time.
4. Replace derived scale views with independently maintained, causal multi-timescale learner state where source data supports it.
5. Add corresponding mobile Mechanics presentation and end-to-end tests for Axum, Drogon, MongoDB recovery, live/backtest parity and owner isolation.
6. Run the repository's Rust, frontend and integration validation on the exact master commit before marking this work complete.

## Safety

Temporal eligibility is an additional decision-readiness condition. It does not authorize execution. Existing signal thresholds, account authorization, position sizing, exposure controls, broker validation, protective orders, kill switches and reconciliation remain authoritative. No real-money orders are submitted by this implementation.
