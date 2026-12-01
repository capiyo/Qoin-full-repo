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
| `OrderFlowImbalance` | Signed aggressor trade flow imbalance | V1 state feature, clamped to [-1, 1] | Binance, Coinbase, Kraken when recent trade flow exists |
| `LiquidityImbalance` | Signed top-of-book bid/ask liquidity imbalance | V1 state feature, clamped to [-1, 1]; observed only while Binance book data is fresh (≤60s) | Binance USD-M only |
| `RealizedVolatility` | EWMA absolute-return volatility feature | V1 volatility feature (`ewma_abs_return / 0.01`), clamped to [-1, 1] | Binance, Coinbase, Kraken when a trade price exists |
| `Correlation` | Same-venue, same-quote completed-minute return correlation | Pearson correlation, clamped to [-1, 1] | All three when an eligible peer and at least 12 aligned minute returns exist |
| `Covariance` | Same-venue, same-quote completed-minute return covariance | `tanh(mean_covariance × 1,000,000)`, [-1, 1] | Same conditional peer requirement |
| `Beta` | Same-venue, same-quote return beta | `tanh(mean_beta)`, [-1, 1] | Same conditional peer requirement |
| `CorrelationBreakdown` | Absolute difference between early- and late-window correlations | `abs(late - early) / 2`, [0, 1] | Same conditional peer requirement |
| `RelativeStrength` | Difference in mean completed-minute returns | `tanh(mean_return_difference × 100)`, [-1, 1] | Same conditional peer requirement |
| `RegimeCorrelationStress` | Mean absolute peer correlation | Mean absolute Pearson correlation, [0, 1] | Same conditional peer requirement |
| `FundingPressure` | Funding-rate pressure | `funding_rate × 100`, clamped to [-1, 1] | Binance USD-M only |
| `OpenInterestChange` | Relative open-interest change | `relative_open_interest_change × 100`, clamped to [-1, 1] | Binance USD-M only |
| `LiquidationPressure` | Signed liquidation pressure | `liquidation_pressure / 10`, clamped to [-1, 1] | Binance USD-M only |
| `Basis` | Futures/mark basis pressure | `basis_bps / 25`, clamped to [-1, 1] | Binance USD-M only |

This is at most 13 coordinates, not a target of 20. The producer's current implementation does not populate the other 41 coordinates. In particular, although Binance supplies book data, the current market-vector producer does not emit `SpreadBps` or `OrderBookDepth` as market-vector coordinates; those are not qualified for this adaptive model yet. Coinbase and Kraken are trades-only in the stated provider integration, so funding, open interest, liquidation, basis, and book-derived coordinates are not qualified there. Cross-asset coordinates are conditional on same-venue/same-quote peers and sufficient completed-minute history; otherwise they remain missing.

All adaptive calculations consume only observed values from the existing normalized [-1, 1] coordinates. Coordinate quality remains in the shared vector payload for audit, but the initial adaptive calculations do not use it as an additional learned coefficient. No new rescaling, zero-imputation, or synthetic feature generation is permitted in the initial implementation.

## Experiment-log constraints

`docs/EXPERIMENT_LOG.md` is binding:

- Outcome-based adaptive learning is an offline research activity.
- A single completed trade must never update weights; the minimum fit batch is at least two distinct future trade-event IDs (default 16), with event IDs deduplicated across fitted batches and restarts.
- Experiments must use chronological walk-forward evaluation, purging/embargo, frozen configurations before test windows, complete configuration-trial counts, a multiple-testing correction during validation selection, costs and +50% cost stress, and comparisons to simple baselines. The harness uses a one-sided sub-Gaussian union-bound penalty on mean net exit contribution; this is not a Deflated Sharpe ratio, and Sharpe/Sortino remain unreported until mark-to-market equity returns are available.
- No performance or profitability claim is valid until measured and recorded with the required statistics.
- The 1.5x and 2.0x cost-only scenarios scale fees, slippage, market impact, and negative funding cashflows; positive funding credits are unchanged, and fills are not recomputed.

Online ingestion may collect timestamped evidence and matured labels into a non-authoritative shadow ledger. Any online candidate calculation must remain shadow-only and must not mutate the promotable model snapshot. Model fitting, snapshot promotion, and any change to active influence require offline walk-forward evidence and explicit configuration approval. This resolves the requested online shadow observation lifecycle without contradicting the experiment log's offline-learning rule.

## Adaptive extension defaults

- The adaptive model is a separate V2 component; V1 remains the only active decision baseline by default.
- Maximum qualified variables are the 13 coordinates listed above, selected dynamically from observed coordinates; no padding to 20.
- Warm-up is per venue/instrument and defaults to once per instrument. Mongo snapshots use a deterministic per-instrument revision in their append-only event IDs; rollback forces a new persisted snapshot revision so a corrupt record cannot block its replacement. The 60-minute duration, re-warm gap, and minimum stable-frame count (default 30), stability tolerance (default 0.05 on the normalized scale), and snapshot cadence (default 60 seconds) are configuration values. Stages are collect (0–15m), establish (15–30m), measure evolving relationships in shadow (30–45m), and refine/check stability (45–60m). A stable frame requires the directed relationship product to change by no more than 0.05; when there are no pairs, observed variable values are compared. Trading remains disabled until warm-up, stability, validation, and independent risk checks all pass.
- Keep each instrument's live adaptive state in the Axum process cache and persist the complete model configuration/fingerprint plus immutable snapshots in the existing MongoDB `relationship_ledger` collection as `adaptive_model_snapshot` records. Persist at a configurable 60-second cadence and immediately on warm-up phase or learned-state version changes. The typed V2 relationship-event endpoint filters to `event_type` documents so snapshots do not break its schema. On restart, resume the latest valid snapshot and replay intervening persisted market vectors in ascending `(event_time_cutoff_ms, available_at_ms, vector_id)` order using their source-event metadata. Re-warm only if state/anchor/history is absent, invalid/corrupt, or older than the configured maximum resume gap.
- Decision composition defaults are named values `LIVE_WEIGHT = 0.80` and `LEARNED_WEIGHT = 0.20`; they must sum to 1. Both components use the same [-1, 1] scale. The learned score is the normalized weighted mean of observed feature values and directed pairwise products. Feature coefficients and directed relationship coefficients are fitted from the same matured outcome batch, on the same [-1, 1] scale; the pair coefficients are evaluated only against the decision-time relationship snapshot/current observed relationship cells. The matured outcome target is `tanh(realized_return_bps / 100)`; a batch update applies `prior × decay + learning_rate × (mean(target × feature) - prior)`, clamped to [-1, 1]. This split applies to the decision component, not to attention normalization.
- `enable_learned_influence` defaults to false. The learned component is computed and recorded in shadow mode but cannot affect the effective decision until offline walk-forward evaluation passes and the flag is explicitly enabled.
- Labels use only future trade observations after a configured horizon. A label is ineligible until its horizon has elapsed. Each pending outcome stores its decision-time feature snapshot and reference price; no current or future data may enter that snapshot.
- Online Axum mode matures and records labels in a bounded shadow-evidence buffer; it does not fit or change weights. This reconciles online shadow observation with `docs/EXPERIMENT_LOG.md`, which requires outcome-based fitting to occur offline. The offline replay harness explicitly enables `offline_training_mode` and fits batches of at least 16 distinct future trade-event IDs. Overlapping decision snapshots labeled by the same future trade count only once across batch boundaries and restarts. A bounded persisted recent-event-ID ledger prevents a trade from being reused after an earlier batch has been fitted and cleared. Offline updates are bounded (learning rate at most 0.01), decayed, guarded against drift, versioned, checksummed, and rollback-capable. The full model configuration and a stable fingerprint are stored with state/snapshots. Each directed pair retains the latest 64 ordered timestamped samples plus running aggregate/context statistics.
- Output additions are optional V2 fields. Existing V1 fields and semantics remain unchanged. Scores are not probabilities; no probability is exposed without calibration against realized out-of-sample outcomes.
- Real-money execution remains disabled. No broker, order, authentication, or risk-policy code is part of this extension.
