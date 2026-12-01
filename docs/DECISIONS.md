# Engine architecture decisions

Status: design record for the adaptive relationship research extension. Version 1 remains authoritative and unchanged. Version 2 remains research-only until offline evaluation and separate authorization.

## Version 1 baseline

The authoritative implementation is `backend/rust-axum/crates/qoin-vector-engine/src/lib.rs`.

- Seven fixed inputs, in stable order: `order_flow_imbalance`, `liquidity_imbalance`, `volatility`, `funding_pressure`, `open_interest_change`, `liquidation_pressure`, and `basis`.
- A deterministic 7×7 row-wise softmax attention matrix is calculated from clipped input products. It is not learned.
- A fixed seven-element directional template supplies directional coefficients. The engine then computes attended values, top-k selection, interaction contribution, signed score, alignment, angle, magnitude, and spread/magnitude/alignment/angle gates.
- Decisions are `BUY`, `SELL`, `CLOSE`, or `WAIT`.
- The payload exposes score and diagnostics, not a calibrated probability. No probability output exists; consumers must not infer one from score, attention, alignment, or magnitude.
- V1 is the baseline and must remain byte-for-byte behaviorally compatible. Adaptive V2 must not modify its decision function, configuration, thresholds, or risk gates.

## Existing Version 2 components

The existing V2 is not an empty placeholder and must be extended rather than duplicated.

- `crates/qoin-set-theoretic-attention` provides permutation-invariant finite-set vocabulary/embeddings, set algebra, deterministic temperature-scaled cosine attention, relationship records, and append-only relationship-ledger event types.
- Its attention is deterministic and descriptive. It is not trained and its normalized attention values are not probabilities of outcomes, causal effects, or position sizes.
- `src/v2_relationships.rs` validates evidence sets, computes set attention, and appends discovered relationships to MongoDB. It also exposes bounded relationship-ledger reads and discovery handlers.
- `src/v2_evaluation.rs` evaluates relationships against strictly forward price windows after the evidence timestamp, reporting realized return and excursions by relation kind. It explicitly states that this is an association study, not a directional strategy, and that execution costs/fills are not simulated by that report.
- `src/set_ledger.rs` builds deterministic finite-set projections from ordered market events and persists immutable observation and temporal-precedence records. It records event hashes, source identity, timestamps, positive lags, and bounded edge examples. Relations are explicitly non-causal.
- `docs/V2_LEDGER_OPERATIONS.md` describes the append-only MongoDB ledger, bounded maintenance, corrections by superseding records, and operational gaps. Durable resumable backfill, complete integrity scans, two-person correction approval, and full maintenance-report storage are not all wired end-to-end.
- The current temporal ledger is a bounded 60-second event-ordering model. It does not represent context-dependent informativeness, rolling lead/lag estimates across market-vector coordinates, regime-specific relationship reversal, or a validated adaptive decision component.
- V2 remains research-only. It does not replace V1, change V1 decisions, authorize a broker, or submit orders.

The adaptive extension therefore adds versioned market-vector relationship state and outcome-label lifecycle alongside these existing V2 structures. It does not replace set attention or reinterpret existing ledger events.

## Shared market-vector schema and provider evidence

`crates/qoin-market-space` defines 53 stable coordinates. Every coordinate is explicitly `observed`, `missing`, or `not_applicable`; observed values are finite and normalized to [-1, 1], with quality in (0, 1]. Missing and not-applicable coordinates have no numeric value and quality zero. They must never be silently converted to zero.

The current producer is `src/market_vector.rs`. The adaptive model may consume only coordinates actually marked observed in a persisted vector. A coordinate being present in the 53-coordinate enum is not proof that a provider currently supplies it.

The initial qualified set is deliberately limited to coordinates the current producer can populate:

| Coordinate | Definition | Scaling / clamp | Provider qualification |
|---|---|---|---|
| `OrderFlowImbalance` | Signed aggressor trade flow imbalance | Existing V1-derived value, clamped to [-1, 1] | Binance, Coinbase, Kraken when trade flow exists |
| `RealizedVolatility` | EWMA absolute-return volatility feature | Existing V1-derived value, clamped to [-1, 1] | Binance, Coinbase, Kraken when return history exists |
| `Correlation` | Same-venue, same-quote completed-minute return correlation | Pearson correlation, [-1, 1] | All three when at least one eligible peer and sufficient aligned history exist |
| `Covariance` | Same-venue, same-quote completed-minute return covariance | Existing producer maps scaled covariance through tanh, [-1, 1] | Same conditional peer requirement |
| `Beta` | Same-venue, same-quote return beta | Existing producer maps beta through tanh, [-1, 1] | Same conditional peer requirement |
| `CorrelationBreakdown` | Absolute difference between early- and late-window correlations | Existing producer scales/clamps to [0, 1] | Same conditional peer requirement |
| `RelativeStrength` | Difference in mean completed-minute returns | Existing producer scales through tanh, [-1, 1] | Same conditional peer requirement |
| `RegimeCorrelationStress` | Mean absolute peer correlation | Mean absolute correlation, [0, 1] | Same conditional peer requirement |
| `FundingPressure` | Funding-rate pressure | Existing V1-derived value, clamped to [-1, 1] | Binance USD-M only |
| `OpenInterestChange` | Relative open-interest change | Existing V1-derived value, clamped to [-1, 1] | Binance USD-M only |
| `LiquidationPressure` | Signed liquidation pressure | Existing V1-derived value, clamped to [-1, 1] | Binance USD-M only |
| `Basis` | Futures/mark basis pressure | Existing V1-derived value, clamped to [-1, 1] | Binance USD-M only |

This is at most 12 coordinates, not a target of 20. The producer's current implementation does not populate the other 41 coordinates. In particular, although Binance supplies book data, the current market-vector producer does not emit `SpreadBps` or `OrderBookDepth` as market-vector coordinates; those are not qualified for this adaptive model yet. Coinbase and Kraken are trades-only in the stated provider integration, so funding, open interest, liquidation, basis, and book-derived coordinates are not qualified there. Cross-asset coordinates are conditional on same-venue/same-quote peers and sufficient completed-minute history; otherwise they remain missing.

All adaptive calculations consume the existing normalized [-1, 1] coordinate and its quality. No new rescaling, zero-imputation, or synthetic feature generation is permitted in the initial implementation.

## Experiment-log constraints

`docs/EXPERIMENT_LOG.md` is binding:

- Outcome-based adaptive learning is an offline research activity.
- A single completed trade must never update live weights.
- Experiments must use chronological walk-forward evaluation, purging/embargo, frozen configurations before test windows, complete configuration-trial counts, costs and +50% cost stress, and comparisons to simple baselines.
- No performance or profitability claim is valid until measured and recorded with the required statistics.

Online ingestion may collect timestamped evidence and matured labels into a non-authoritative shadow ledger. Any online candidate calculation must remain shadow-only and must not mutate the promotable model snapshot. Model fitting, snapshot promotion, and any change to active influence require offline walk-forward evidence and explicit configuration approval. This resolves the requested online shadow observation lifecycle without contradicting the experiment log's offline-learning rule.

## Adaptive extension defaults

- The adaptive model is a separate V2 component; V1 remains the only active decision baseline by default.
- Maximum qualified variables are the 12 coordinates listed above, selected dynamically from observed coordinates; no padding to 20.
- Warm-up is per instrument and defaults to once per instrument. The 60-minute duration and re-warm gap are configuration values. Stages are collect (0–15m), establish (15–30m), learn interactions in shadow (30–45m), and refine/check stability (45–60m). Trading remains disabled until warm-up, validation, and independent risk checks all pass.
- Persist state and immutable versioned snapshots in MongoDB. Resume after restart. Re-warm only if state is absent, invalid/corrupt, or older than the configured maximum resume gap.
- Decision composition defaults are named values `LIVE_WEIGHT = 0.80` and `LEARNED_WEIGHT = 0.20`; they must sum to 1. Both components use the same documented [-1, 1] scale. This split applies to the decision component, not to attention normalization.
- `enable_learned_influence` defaults to false. The learned component is computed and recorded in shadow mode but cannot affect the effective decision until offline walk-forward evaluation passes and the flag is explicitly enabled.
- Labels use only future observations after a configured horizon. A label is ineligible until its horizon has elapsed. No current or future data may enter the feature snapshot for an earlier decision timestamp.
- Learning proposals are batched, bounded, decayed, guarded against drift, versioned, and rollback-capable. A single completed trade cannot update model weights.
- Output additions are optional V2 fields. Existing V1 fields and semantics remain unchanged. Scores are not probabilities; no probability is exposed without calibration against realized out-of-sample outcomes.
- Real-money execution remains disabled. No broker, order, authentication, or risk-policy code is part of this extension.
