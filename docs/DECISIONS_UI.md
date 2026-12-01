# Qoin Mechanics UI decisions

Status: implementation committed to `master`; all builds, typechecks, lint and tests remain **NOT RUN**.

## Scope and authority

- Mechanics is a presentation-only surface. It does not change the engine, trading decisions, thresholds, authentication, order flow or backend.
- V1 remains authoritative. The UI renders the supplied V1 decision and diagnostics; it never derives a replacement decision.
- The V1 contract has exactly seven named inputs: `order_flow_imbalance`, `liquidity_imbalance`, `volatility`, `funding_pressure`, `open_interest_change`, `liquidation_pressure`, and `basis`.
- V1 attention is the deterministic, hand-specified 7×7 softmax matrix.
- V1 has no probability output. Score, alignment, angle, magnitude, attention and contributions must never be presented or transformed into a probability or confidence percentage.
- Learned relationship weights and variable expansion up to 20 are separate engine work. The UI consumes additive `adaptive_v2` fields only when the payload supplies them; it does not implement, emulate or promote the learning process.
- The currently documented producer may qualify fewer than 20 variables. Twenty is a ceiling, not a target.

## Payload-driven rendering

- Variable names come from the decision payload (`feature_names`, feature trace, feature/raw-input keys, adaptive variable weights and relationship endpoints). There is no UI-owned variable count or canonical display list.
- Payload positions are used when present. Otherwise `@qoin/core` creates deterministic grid positions from the payload variable names. Platform renderers do not calculate positions.
- Vector values, direction, magnitude, scaling, clamping and weights are displayed only when their source fields exist. A missing value remains missing.
- Directed wires come only from supplied V1 attention entries or additive V2 relationship cells. The only visibility cutoff is `QOIN_MECHANICS_WIRE_VISIBILITY_CUTOFF` in `@qoin/core`; no top-N truncation is applied.
- When an adaptive V2 cell supplies only lagged association fields, source-leading and target-leading values are rendered as their respective explicit directions. The UI does not mirror a one-way relationship or infer a missing reverse edge.
- An adaptive relationship matrix is not called learned unless the payload explicitly identifies its mode. Live/learned composition appears only when the payload includes composition fields.
- The canvas contains vectors and wires, not property tables. Selecting a vector opens its raw/normalized/scaling/clamping/direction/magnitude/weight/spacing and strongest interactions. Selecting the decision strip opens contributions, strategy weights, gate diagnostics and supplied thresholds.

## Motion and connectivity

- The existing `subscribeQoinStream` stream is the sole source of new Mechanics frames. No polling timer or idle animation is added.
- `@qoin/core` owns frame construction, deterministic layout, wire filtering, selection state, interpolation and stale-frame behavior.
- Platform animation state lives in refs, outside React state. A short requestAnimationFrame interpolation is scheduled only after a changed frame and settles after the configured duration.
- Reduced-motion preference disables interpolation.
- A disconnected stream freezes the last frame and marks the decision strip stale. Reconnection resumes from the frozen frame; stale values are never animated as live.

## Platform rendering

- Web and Tauri use the same HTML Canvas Mechanics component. The Mechanics screen does not call `simulate_vector_motion`.
- React Native uses `react-native-svg` as its native vector renderer and consumes the same `@qoin/core` frame model.
- Web and mobile do not maintain separate variable layout, wire-filtering or selection calculations.

## Permanent product principles

- Show only what the user needs to interact with.
- No onboarding, welcome, tutorial or promotional overlays.
- No top title bars, subtitles, counts or status badges on Mechanics.
- The floating circular bottom navigation is the only navigation.
- Use the dark Qoin theme and a spacious continuous vector space.
- Mechanics opens only after selecting an instrument. Detail sheets open only after selecting a vector or the decision strip.
- Detail sheets dismiss by swipe or tapping outside; no confirmation dialogs.
- Archive, Explore, profile and instrument cards remain unchanged.

## Verification policy

- Tests are authored but not run.
- No build, typecheck, lint, install or test command has been executed for this work.
- See [VERIFY_UI.md](./VERIFY_UI.md) for exact commands, package names, commit coverage and expected outcomes.
