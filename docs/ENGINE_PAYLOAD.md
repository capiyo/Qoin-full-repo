# Engine payload contract

Status: additive V2 research payload. V1 remains authoritative and unchanged. No probability is exposed.

## Existing V1 payload

The ingestion decision document continues to emit the existing V1 fields with their existing meanings:

- \`model_version: qoin-seven-force-vector-v1\`
- \`decision\`: \`BUY\`, \`SELL\`, \`CLOSE\`, or \`WAIT\`
- \`score\`: signed, clamped directional score
- \`alignment\`, \`angle_radians\`, \`angle_degrees\`, \`magnitude\`
- \`decision_vector\`, \`attention\`, \`attended_features\`
- \`feature_names\`, \`features\`, \`raw_inputs\`, \`feature_trace\`
- \`diagnostics\`, \`strategy_parameters\`, \`config_fingerprint\`, and existing input/data-coverage metadata

V1 has seven fixed inputs and deterministic 7×7 softmax attention. It emits no probability. Do not infer a probability from score, attention, alignment, angle, or magnitude.

## Additive V2 field

The ingestion decision adds \`adaptive_v2\`. It does not replace or rewrite any V1 field and does not change the V1 action.

When the market vector was persisted and the shadow lifecycle updated successfully, the field serializes \`AdaptiveDecision\`:

| Field | Type | Meaning |
|---|---|---|
| \`live_score\` | number | Existing V1 signed score supplied to V2 |
| \`learned_score\` | number | Shadow relationship component on the same [-1, 1] scale |
| \`composition.live_weight\` | number | Default 0.80, configurable |
| \`composition.learned_weight\` | number | Default 0.20, configurable; weights must sum to 1 |
| \`composition.live_component\` | number | live weight × live score |
| \`composition.learned_component\` | number | learned weight × learned score |
| \`composition.candidate_composed_score\` | number | Candidate weighted score, clamped to [-1, 1] |
| \`composition.effective_score\` | number | Live score while shadow-only; candidate score only when explicitly enabled and all gates pass |
| \`composition.learned_influence_enabled\` | boolean | True only when config flag, warm-up, validation, and risk checks all pass |
| \`composition.mode\` | string | \`shadow\` or \`active\` |
| \`learned_state_version\` | integer | Monotonic version of the shadow learning snapshot |
| \`warmup\` | object | Start/last-observed timestamps, lifecycle phase, stable frame count, trading gate |
| \`matrix\` | array | Directed pairwise relationship cells |
| \`variable_weights\` | object | Per-coordinate shadow weights keyed by market-feature name |
| \`relationship_weights\` | object | Learned directed pair coefficients keyed as \`source::target\`; applied only to observed relationship cells |
| \`trading_enabled\` | boolean | V2 warm-up/validation/risk gate only; does not enable real-money execution |

Each matrix cell includes source and target coordinate names, observation count, contemporaneous association mean, source-leads-target and target-leads-source lagged association means, optional low/high volatility and volume context means, volatility/volume regime-reversal indicators, the latest 64 ordered timestamped samples (source/target event time, lag-reference event time, availability time, values and observed context), and latest event/availability timestamps. These are descriptive associations, not causal effects. Volume context is absent unless the shared vector actually marks `VolumeDelta` observed; the current producer does not populate it.

The current producer qualifies at most 13 coordinates from the 53-coordinate shared schema. Missing and not-applicable coordinates are omitted from variable values and are never zero-filled. The set is selected dynamically from observed coordinates. The maximum of 20 is a ceiling, not a target.

## Non-success states

If no qualifying market vector exists, \`adaptive_v2\` is:

- \`{ "status": "no_qualified_market_vector", "mode": "shadow" }\`

If the market vector could not be persisted:

- \`{ "status": "market_vector_not_persisted", "mode": "shadow" }\`

If the shadow lifecycle cannot update or persist:

- \`{ "status": "shadow_unavailable", "mode": "shadow", "reason": "..." }\`

These states do not change V1 decisions. A client must treat them as unavailable shadow diagnostics, not as a fallback decision.

## Safety and interpretation

- \`enable_learned_influence\` defaults to false. The effective score therefore remains the V1 live score.
- The 0.80/0.20 composition is a score composition. It does not constrain attention weights or attention normalization.
- No probability, confidence percentage, expected return, or causal attribution is included.
- The V2 trading gate is informational/research-only. It does not authorize broker access, live orders, or changes to the global execution kill switch.
- Real-money execution remains disabled.
