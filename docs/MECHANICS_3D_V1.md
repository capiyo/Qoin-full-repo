# Qoin 3D vector mechanics V1

## Authoritative inputs

The seven nodes in the desktop 3D mechanics view now correspond to the authoritative Qoin V1 feature order: order-flow imbalance, liquidity imbalance, volatility, funding pressure, open-interest change, liquidation pressure and basis. Node displacement is derived from the attended feature values; pairwise edges use the engine's 7×7 attention matrix. The renderer is a 3D scene projected onto a canvas, with interactive rotation/zoom and live decision updates.

## Deterministic 3D motion

The `qoin-vector-motion` crate adds bounded 3D particle integration with a spatial hash, deterministic coincident-particle separation, finite-input checks, damping and bounded force/position/velocity. The authenticated endpoint `POST /internal/mechanics/3d/simulate` exposes this as a visualization/research simulation. It does not create signals or authorize orders.

Request shape:

```json
{
  "particles": [
    {"id": 1, "x": 0.0, "y": 0.0, "z": 0.0, "weight": 1.0}
  ],
  "config": {
    "bullish": 0.2, "bearish": -0.1, "structural": 0.15,
    "iterations": 48, "repulsion": 0.012, "damping": 0.88
  }
}
```

The simulation caps input at 512 particles and 120 iterations. Invalid, duplicate or non-finite inputs fail closed. The endpoint is separate from the authoritative seven-force trading decision and is never an execution path.

## Provider-neutral visualization contract

The renderer is downstream of Qoin's canonical market state and decision payload. It must not call a broker/provider API, parse vendor-native records, or branch on provider names. The ingestion adapters normalize their observations into the common event pipeline; the market-state/vector services remain authoritative; the mechanics renderer consumes only the resulting decision, market-state and replay-frame contracts. Therefore a newly enabled provider or asset class does not require a new renderer.

- **Web and Tauri:** `MechanicsScreen` renders the server-simulated particle geometry in the WebGL canvas. It builds the scene from the selected instrument's current Qoin decision and can consume timestamped replay positions.
- **Mobile:** `MobileMechanicsScreen` now sends the same decision-derived particle set and motion parameters to the authenticated `/internal/mechanics/3d/simulate` endpoint. The native SVG surface projects the returned 3D coordinates into its view and uses replay-frame coordinates when replaying. If the endpoint is unavailable, it preserves the deterministic mechanics layout; it does not invent a simulation result.
- **Safety:** The 3D endpoint remains visualization-only (`simulation_only=true`, `execution_authorized=false`). Its output never changes the seven-force signal, strategy, risk gate, order routing or broker execution.

Provider support is determined by the upstream normalized event/decision pipeline, not by this renderer. Historical provider replay still requires a licensed dataset and a verified state-paced runner path; a 3D renderer integration is not evidence that every provider's historical data is available.

## Live market-state updates

The existing authenticated `/api/v1/stream` WebSocket publishes each accepted `market.update` after the state-paced live event handler has applied the canonical event and committed its compact checkpoint/decision state. The web and mobile Mechanics screens consume the same `QoinMarketState` and decision contracts from that stream. Each renderer feeds the latest live state into the same authenticated `/api/v1/mechanics/3d/simulate` visualization-only endpoint; bursty updates are coalesced with a trailing throttle so the latest observation is simulated at a bounded cadence rather than issuing one request per tick. A stale or unavailable feed is surfaced by the existing stream status, and the renderer retains its last valid geometry rather than manufacturing market observations.

The live geometry may respond to order-flow imbalance, liquidity imbalance, volatility, funding, open-interest change, liquidation pressure, and basis between five-minute decision boundaries. These are visual inputs only: they do not create an additional signal, modify the seven-force engine, bypass learning-only/warm-up checks, or authorize broker execution. The live stream currently represents research/decision state; the state-paced path explicitly records `execution_mode=decision_only` and `broker_order_submitted=false`.

## Frontend Live / Backtest mode routing

- Web Archive instrument cards expose a per-instrument Live / Backtest switch. Selecting either mode persists the preference under `qoin:archive-card-modes` and navigates to the canonical `/app/instrument/:symbol/vector` or `/app/instrument/:symbol/backtest` route. The live Mechanics header and historical research header expose the same switch so users can move between modes without returning to Archive.
- Mobile instrument cards expose the same two-mode selection. The preference is persisted in AsyncStorage under the same key; selecting a mode opens the instrument screen in the corresponding live Mechanics or historical Backtest view. The live Mechanics header links to Backtest and the Backtest header links back to Live.
- Live mode uses the existing authenticated Qoin market WebSocket and the selected instrument's canonical market state/decision; the 3D renderer consumes the shared simulation API. The live broker route preview remains a separate, gated execution/readiness function and is not invoked by changing display mode.
- Backtest mode uses the existing persisted-event backtest and walk-forward APIs exposed by the current frontend. The provider-neutral Mongo historical source added in the state-paced migration is **not yet wired to a production state-paced backtest route**; do not represent the current Backtest screen as proof that this newer runner is active. The synthetic state-paced endpoint remains a fixture only.
- Switching modes is navigation and research selection only. It never starts, pauses, or submits broker orders.
