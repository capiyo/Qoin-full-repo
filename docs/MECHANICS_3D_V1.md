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
