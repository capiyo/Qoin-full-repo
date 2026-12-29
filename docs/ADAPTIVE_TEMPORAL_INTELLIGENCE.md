# Adaptive Temporal Intelligence

## Purpose

Qoin does not use a universal one-hour learning or decision warm-up. The five-minute provider window remains a causal processing boundary, not a learning duration. Horizons are expressed as completed windows and estimated from current evidence.

## Existing adaptive temporal engine

- `AdaptiveMechanicsConfig` defaults to no elapsed-time warm-up.
- `AdaptiveTemporalEstimate` reports separate learning, observation, decision and edge-validity horizons, confidence, uncertainty, relationship stability, maturity, decay pressure, lifecycle status and scale estimates.
- The estimator uses provider-supported feature coverage, pairwise relationship evidence and market-data freshness. It does not modify directional thresholds, sizing or risk policy.
- The authoritative live event handler and provider-backed backtest use the same adaptive Mechanics evaluator. Decisions are evaluated before the current completed window is learned.
- MongoDB stores instrument/schema-specific relationship checkpoints and compact temporal event history.

## Edge identity and lifecycle added in this stage

The Rust `edge_lifecycle` module now maintains a persistent edge state per canonical instrument and venue.

An edge identity is derived from:
- Canonical instrument and venue.
- Schema fingerprint.
- Coarse learned relationship topology.
- QoinVector attention topology.
- Direction.
- Originating temporal scale.
- Edge generation.

Instantaneous feature movement is treated as an observation rather than automatically creating a new edge generation. A material relationship-topology change or directional reversal supersedes the prior edge and records an invalidation transition. A new generation starts with zero maturity.

Lifecycle state is advanced only on strictly later completed provider windows:
- `DETECTED`
- `DEVELOPING`
- `MATURING`
- `VALIDATED`
- `DECISION_ELIGIBLE`
- `EXPIRED` or `INVALIDATED`

The state records first detection, relationship formation, maturity, validation, eligibility, first deterioration, peak strength, current strength, decay progression, remaining-validity estimate, dominant scale and transition history. Natural expiry is based on observed strength decay relative to the edge's own peak; no wall-clock expiry timer is used. Insufficient feature coverage pauses lifecycle progression rather than being interpreted as expiry. Stale market data is exposed separately from insufficient feature coverage. A gap between provider windows is recorded as an unclassified no-event interruption; it does not expire an edge. The engine deliberately does not claim that a no-event gap is market inactivity rather than a feed outage without an authoritative market-session calendar.

The live path fails closed unless the current edge state is decision-eligible. The scanner independently rejects adaptive-mechanics-v1 candidates unless the persisted nested lifecycle eligibility flag is true; missing lifecycle metadata fails closed. The state-paced backtest invokes the same lifecycle transition function chronologically and stores lifecycle state in each adaptive decision. Existing broker authorization, market freshness, sizing, exposure, risk, protective-order and reconciliation controls remain in force.

## Independent temporal scales

Each edge maintains independent short, developing and long scale learners. Each learner has its own observation count, effective horizon, signed strength mean, dispersion, relationship stability, convergence, maturity, decay pressure, confidence, uncertainty and completed/timely outcome counts. Each learner's smoothing response uses its own currently estimated horizon. Completed timing outcomes are accumulated per scale across edge generations and seed new edge learners. Completed lifecycle timing outcomes are accumulated per scale and carried into new edge generations; dominant-scale selection incorporates the scale's smoothed timing usefulness.

The dominant scale is selected from the learner evidence. Opposing confident signed scale states are surfaced as scale disagreement; a short-scale reversal can therefore coexist with a continuing longer-scale relationship without automatically replacing the edge.

## Causal temporal outcome calibration

When an edge actually expires or is invalidated, the engine records an outcome only at the terminal observation time. The instrument-local calibration records:
- Completed edge count.
- Mean time to maturity.
- Mean observed edge lifetime.
- Mean peak strength and decay at completion.
- Timely, late and unpromoted edge counts.
- Last outcome-availability timestamp and calibration version.

An edge is classified as timely when decision eligibility was reached before observed deterioration (or no deterioration occurred); it is late when deterioration preceded eligibility; it is unpromoted when the edge completed without a decision-eligibility timestamp. The estimator uses completed lifecycle observations to adapt learning and validity horizons and reduces the decision horizon when prior lifecycle outcomes show late promotion. These updates do not modify directional signal thresholds or trading risk policy.

Historical calibration is chronological: the completed edge is incorporated only after its terminal timestamp, so it cannot influence the decision that preceded its completion. Backtests use the same transition and calibration functions while replaying windows in order.

**Important limitation:** these are lifecycle-timing outcomes, not verified profitable-trade outcomes. Actual broker/PnL success labels are not yet fed into temporal calibration.

## MongoDB persistence and APIs

MongoDB is authoritative. The live runtime checkpoint stores the learner and current edge state. `adaptive_edge_observations` stores compact per-window edge/scale snapshots and later receives the terminal timing outcome. `adaptive_edge_lifecycle_events` stores idempotent transitions, including invalidation of superseded edge IDs. Unique indexes protect edge/time identities. The temporal-history endpoint returns sanitized edge observations and calibration state through the existing authenticated Axum/Drogon route.

Raw market rows are not copied into these edge collections. Existing short-lived `market_signal_history` remains a source for the current signal trace; long-lived edge observations are separate.

## Frontend

The existing web and React Native Mechanics screens now display edge identity/generation, direction, lifecycle, strength/peak, maturity, decay, remaining-validity estimate, scale disagreement and independent scale learner statistics. Web Mechanics also reads persisted edge history and instrument-local temporal calibration. The mobile interface displays current edge and calibration state, including data-availability status and missed observation windows. No mock live metrics are introduced.

## Remaining work — not yet complete

1. Add authoritative market-session calendars so no-event gaps can be classified as instrument inactivity versus provider interruption. Current gaps are deliberately marked unclassified.
2. Add hierarchical cross-instrument calibration by market class with instrument-local shrinkage. Current calibration is instrument-local.
3. Feed verified broker execution/reconciliation outcomes and causal market-return outcomes into temporal calibration. Current timing labels do not represent profitability.
4. Add full integration tests for MongoDB restart recovery, concurrent event idempotency, Axum/Drogon API authorization, live/backtest parity, expired-edge scanner rejection and web/mobile rendering.
5. Resolve any existing repository formatting/CI failures, run all Rust, web and mobile validation on the latest master commit, and record the exact passing evidence.

## Safety

Temporal eligibility is an additional readiness condition, not execution authorization. No real-money orders are submitted by this implementation. Existing risk gates and execution protections remain authoritative.


## Time-to-peak calibration (20 December 2026)

Completed edges now persist the event timestamp at which their maximum observed strength was first reached. The chronological terminal-outcome learner updates a confidence-counted mean time-to-peak in observation windows only when that peak timestamp is within the edge's detectable-to-completion interval. Historical records without this optional field remain readable. Live and state-paced backtest paths pass the same timestamp into the shared calibration function. The authenticated temporal-history response and both Mechanics clients expose the learned mean and its observation count; clients show a pending state when no eligible peak observations exist. This remains lifecycle-timing evidence, not profitability feedback.


## Evidence-only maturity timing and checkpoint integrity (20 December 2026)

Calibration schema v2 now separates completed-edge count from the number of edges that actually reached maturity. The mean maturity time is updated only from a valid first-maturity timestamp; edges that expire or are invalidated before maturity do not masquerade as slow-maturing observations. Time-to-peak is independently confidence-counted from a valid peak timestamp. Terminal timestamps are checked against the edge's detectable and completion interval before any calibration update. Existing v1 checkpoints migrate with safe defaults and retain their legacy maturity mean as explicitly identified prior evidence.

Checkpoint restoration now rejects non-finite or out-of-range temporal means, impossible calibration counts, invalid scale outcome counters, pair counts beyond the observation count, and invalid diagonal accumulators. Legacy records with missing maturity sample counts remain readable.

The web and mobile Mechanics panels display the matured-edge sample count alongside the learned maturity mean. The temporal-history API returns the new count through the persisted calibration document.

## Live dispatch lifecycle enforcement

The shared live dispatch path now reads the latest market signal snapshot for the selected venue and symbol before broker preflight. If that snapshot is adaptive Mechanics, dispatch requires a persisted edge_execution_eligible flag, a DECISION_ELIGIBLE lifecycle, a non-empty edge identity and generation, matching canonical instrument, venue and direction, a fresh event timestamp, and no expiry or invalidation. The opening order's approval record stores the originating edge ID, generation, direction and eligibility timestamp for later reconciliation.

Reduce-only close orders bypass the entry-edge gate so an expired entry edge cannot prevent risk-reducing exits. Existing authorization, scanner lease, kill switch, quote freshness, portfolio risk, sizing, broker validation, protective-order and reconciliation checks remain unchanged.

Validated opportunity promotion now persists the compact adaptive edge lifecycle fields required by scanner filtering. The scanner rejects adaptive candidates without a persisted eligible edge, including missing lifecycle identity, direction or generation.

## Verification status

The most recent completed full Rust test execution before the latest checkpoint and live-dispatch changes reported 626 passed, 14 failed and 6 ignored. The adaptive relationship test was corrected to isolate relationship coupling from the independent learned/live feature blend, and the state-paced fixture was corrected to expect all 14 completed windows. The remaining failures included broker execution, inverse-contract, broker catalogue, portfolio-risk, account-routing and execution-lifecycle tests; these are not being masked by changing risk assertions. Latest verification for the subsequent fixes is pending and no full-suite pass is claimed.


## Binance Options capability contract — implementation update

The Binance Options provider now owns its native EAPI endpoint contract, catalogue normalization, exact decimal parsing, trade parsing and depth-book parsing. The global catalogue and child scanner delegate to this provider module rather than interpreting Options-specific fields inline.

The provider advertises only the currently declared adaptive features: `derivative_order_flow`, `liquidity_spread`, and `realized_volatility`. It does not advertise implied volatility, put/call pressure, or chain-derived features without validated feeders. Native option contracts are promoted to canonical instrument definitions only when the underlying, quote asset, expiry, strike, option right, contract unit, price tick and quantity step are valid. Incomplete records remain discoverable but are explicitly marked not engine-ready, and the hierarchy does not create or retain a running instrument child for them.

The current canonical status still records `quote_pipeline_pending`. Provider parsing and capability registration do not prove that the complete quote-to-Mechanics pipeline is production-ready. Exact-head Rust and integration workflows are pending; no test pass or live readiness is claimed.


## Instrument opportunity timing contract (2026-12-26)

The Rust backend now contains `instrument_pipeline.rs`, a versioned instrument-engine event and timing contract. The timing evidence is explicit rather than a universal one-hour duration:

- Earliest/latest entry timestamps, signal freshness deadline and opportunity expiry.
- Entry trigger and invalidation conditions.
- Maximum entry slippage.
- Expected holding horizon, edge-expiry timestamp and reassessment cadence.
- Mandatory protective-stop requirement and exit/invalidation conditions.
- Timing model version, calculation time, market-state time, confidence and uncertainty.

Validation fails closed for stale or contradictory timestamps, low confidence, empty trigger/invalidation evidence, missing protective stops, invalid reassessment cadence or incomplete exit conditions. Entry state is distinguished as developing, window-open or expired. This contract is a persistence/validation primitive; the current state-paced live decision producer has not yet been migrated to emit this complete contract, and no claim is made that these entry/exit instructions already control broker positions.

The same module defines a durable MongoDB engine-event outbox and unique Archive opportunity identity. Outbox indexes are initialized during global scanner startup. Engine event publication, child-scanner consumption, outcome-trained timing calibration and live exit-instruction delivery remain integration work. The existing temporal estimator and edge lifecycle must remain the source of evidence; do not synthesize timing values to satisfy the new schema.


## Archive update delivery

Validated owner-scoped scanner opportunity promotion now persists a deterministic Archive invalidation record and emits a privacy-safe websocket message. Web and React Native clients refetch the authenticated owner opportunity list on receipt. The websocket message is not an opportunity payload and contains no owner/account evidence; MongoDB remains authoritative.

## Live instruction and outcome evidence contracts

The instrument pipeline defines deterministic execution identities scoped by owner, account, instrument, opportunity, strategy version and intent. Position-management instructions require an exact position identity and a live expiry. A submitted instruction remains awaiting broker confirmation; it cannot become confirmed without a provider execution identity and reconciliation status of `confirmed`. Timing outcomes are append-only, instrument/edge/model scoped and rejected unless the evidence availability timestamp is strictly later than the decision timestamp. These persistence contracts are not yet connected to the authoritative Live position manager or an outcome-trained timing parameter updater.

## Activity-bar adaptive timing foundation — 2026-12-27

The branch adds `backend/rust-axum/src/adaptive_timing.rs` as an extension to the existing Mechanics decision producer, not a second directional engine.

- Activity progression uses monotonically increasing completed-bar sequence numbers. The state accepts volume bars for non-forex instruments and tick-count bars for forex; it does not accept or retain raw ticks.
- A prediction is persisted in the compact state with its model version and decision-bar sequence before any outcome is available. Scoring requires the corresponding later bar to have been observed by the state; same-bar and future/unobserved outcomes are rejected.
- The timing memory compares 50-, 200- and 800-bar half-life candidates using out-of-sample prediction error and selects the lowest-error candidate.
- Pattern evidence keeps a rolling maximum of 30 independent samples. Repeated overlapping sample keys count once. Promotion requires 30 independent samples, all three walk-forward pass IDs, positive net expectancy after estimated costs, and net expectancy above the momentum baseline.
- Entry requires a validated matching pattern, entry score threshold, consecutive-bar persistence, expected movement above costs, a fresh signal and confirmed broker-side price stop.
- Exit is independent of entry validation and uses the lower exit threshold or explicit invalidation/fade. Open-trade state retains the opening model version. Protective stops can only tighten.
- Per-trade heartbeat loss returns a block-new-entries-and-alert disposition; the heartbeat contract explicitly keeps exits allowed.

**Integration boundary — not yet complete:** this is a serializable, deterministic timing core with unit tests, but it is not yet connected to the authoritative provider activity-bar aggregator, MongoDB checkpoint/restart recovery, scanner child-event transport, shared Live queue, broker-side stop amendment/confirmation, or per-open-trade heartbeat worker. Existing five-minute Mechanics snapshot validation and its API/backtest call sites still exist; do not claim that the runtime has fully switched away from clock-window ingestion until those producers and consumers are migrated. No fixed 60-minute window is introduced by this module.

**Verification:** the new tests have been authored but have not been run in this environment. Treat them as UNTESTED until an exact-head GitHub workflow reports results. No real broker orders, merge or deployment are authorized.

## Build blockers fixed on work/adaptive-timing

The latest master CI run inspected before these changes failed during Rust compilation, before the Rust test suite could run. The branch fixes the MongoDB IndexOptions builder calls in `instrument_pipeline.rs`, rewrites the malformed account-cursor loop in `autonomous_backtest_supervisor.rs`, and replaces the incompatible serde_json method-function references with closures. These fixes are not verified until a new exact-branch CI run completes.
The task branch is based on master commit `51d031e91bf85286ad9c3b687f19e0987d21ff82`, which adds the owner/broker/account/instrument-scoped actor supervisor in `instrument_workers.rs`. The adaptive timing core is not yet attached to `InstrumentWorkerState`; that actor-local typed checkpoint and its MongoDB recovery path are the next integration boundary.


## Per-tick evaluation and selective persistence (28 December 2026)

Live market events are evaluated continuously. A valid tick can now train the instrument's pairwise relationship learner in memory without creating a MongoDB write per event.

- The ingestion handler normalizes the accepted event into bounded rolling market state and constructs a point-in-time `AdaptiveTickSnapshot`. The decision is evaluated against the learner state that existed before this tick is trained, preventing a tick from influencing its own decision.
- After evaluation, `AdaptiveRelationshipState::observe_tick` validates canonical instrument/venue/schema identity, source provenance, feature quality, event/availability timestamps, finite normalized values, and strict event ordering. It updates pair-specific online means, co-moments, counts and correlations using bivariate Welford statistics; missing coordinates advance only pairs that were jointly observed.
- Sampling is capped at one accepted tick per second per instrument. Duplicate, out-of-order, stale, unavailable, malformed, and sub-second samples do not update the learner. Tick observations increment the learner's total evidence count but do not advance completed-window chronology, recent-window stability snapshots, edge lifecycle, or forward directional labels.
- The bounded in-process cache remains limited to 512 instrument/venue entries. It loads the compact learner checkpoint on a cold miss. Tick-trained state is carried into a completed-window checkpoint only when the cache has the same instrument, venue, schema fingerprint, and exact durable checkpoint timestamp; a stale cache cannot overwrite a newer MongoDB checkpoint.
- The five-minute provider boundary remains the durable checkpoint and lifecycle boundary. It merges eligible in-memory tick statistics, observes the completed window, matures only causally available outcomes, advances edge lifecycle, and writes the compact learner/edge checkpoint using optimistic concurrency and idempotent transition/outcome records.
- No MongoDB write is performed for an individual tick. Raw ticks, intermediate rolling snapshots, and per-tick learner copies are not archived. The serialized learner retains its last accepted tick timestamp and sufficient statistics so training survives process restart after the next successful window checkpoint.
- Tick evaluation remains non-executable and is not broker authorization. It cannot directly create or authorize an order.

MongoDB checkpoints remain authoritative across process restarts. If the durable checkpoint cannot be read or validated, the tick path is skipped rather than silently resetting the learner. This path does not claim exact raw-tick replay: recovery resumes from compact pairwise sufficient statistics and lifecycle evidence, not raw event history.

## Provider commission evidence and Live promotion boundary

The Live timing prediction path now adds an owner/account/instrument-scoped provider commission component when the adapter returns the explicit `round_trip_taker_bps` contract. Binance USD-M obtains the current account/symbol taker rate from its signed commission-rate endpoint and normalizes entry plus exit market-order commission to basis points. The result is cached per exact owner/broker/account/instrument key for a short interval; missing schedules are negatively cached rather than repeatedly queried on every market event.

Commission is only one component of total execution cost. A Live timing draft is marked cost-verified only when the exact provider activity bar supplies a fresh observed spread, the owner/account/instrument adapter supplies a fresh normalized round-trip commission schedule, and at least five broker-reconciled fills provide a fresh direction-specific 95th-percentile slippage estimate. The compact commission and slippage evidence is cached by exact owner/broker/account/instrument/direction scope; missing evidence remains unverified and cannot pass the timing entry gate. Financing/funding and other horizon-dependent costs are not yet modeled, so this cost model must not be treated as complete for positions whose holding horizon incurs them. Provider conformance requires a commission schedule; adapters without one remain fail-closed. Poke uses its own spread-derived research estimate and likewise marks it unverified.


## Live position exit evidence gate (28 December 2026)

The instrument worker no longer accepts a caller-supplied timing score or an externally supplied edge-invalidated flag for its Live exit decision. The open-trade checkpoint carries the exact opening pattern key, edge ID, model version, direction and provider position identity. The worker evaluates the corresponding matured directional outcomes itself. It requests risk reduction when that exact edge is faded, lacks validated/verified evidence, has non-positive net expectancy, no longer beats its momentum baseline, or its latest activity bar is stale. A missing or legacy-incomplete opening-edge identity fails closed to an exit decision. This path does not use the trade heartbeat or scanner lease as a reason to block reducing exposure.

This worker decision is consumed by the persistent Live timing-exit supervisor. Confirmed provider positions are restored from the immutable owner/account/position/edge association; when the worker requires risk reduction, the supervisor persists a durable idempotent instruction and invokes the same owner-scoped broker-neutral close service used by manual position closes. An accepted close remains unconfirmed until a fresh provider inventory no longer contains the exact position. Pending/unknown close outcomes are never blindly resubmitted; a new attempt is allowed only after the provider reports a terminal rejected/cancelled/expired order, with a bounded retry count. Exact master-head CI, MongoDB multi-replica recovery and broker sandbox verification are still required before calling this lifecycle fully accepted.




## Broker-confirmed protective stop boundary — 2026-12-28

`modify_live_position_protection` now requires a fresh authoritative pre-change position snapshot before dispatch. A requested stop must strictly tighten the existing provider-confirmed stop in the position's direction; equality and widening are rejected. After the provider acknowledges the modification, the handler fetches the account's open-position inventory again and promotes the operation to `protection_confirmed` only when a fresh, identity-matched snapshot confirms the exact requested stop/take-profit levels and does not remove or widen an existing stop. A provider acknowledgement without matching inventory remains `accepted_unconfirmed`; idempotent replays preserve that non-confirmed state and do not return it as a successful active protection. Regression tests cover directional tightening, stale/mismatched snapshots and removal/widening of an existing stop.

Confirmed opening fills are registered in the owner/account/position/edge association described below. The persistent timing-exit supervisor consumes the worker's exit decision and dispatches through the reusable broker close service; accepted closes remain subject to provider-inventory reconciliation and bounded retry only after a terminal provider rejection/cancellation/expiry.

## Confirmed-fill Adaptive Timing position association — 2026-12-28

The Live order reconciliation path now links an opening edge to a provider position only after durable broker execution reports have produced a non-zero `OrderLifecycle.filled_quantity` and the provider returns a fresh, account-scoped open-position inventory. Registration verifies report broker/account/order identity, the last cumulative fill quantity, the owner-scoped portfolio-risk approval carrying the Adaptive Mechanics relationship fingerprint, edge ID, model version and direction, and a unique unambiguous provider position matching instrument and side. A new association is withheld unless provider position quantity exactly equals confirmed fill quantity; an existing association can be refreshed from the provider's current quantity for subsequent partial-close observations. A missing protective stop, stale/mismatched inventory, multiple matching positions, missing approval or conflicting immutable edge identity does not create a guessed association.

MongoDB collection `live_position_timing_associations` uses a unique owner + broker + account + provider-position identity. Updates carry an atomic monotonic `association_fencing_generation` compare-and-increment fence and preserve immutable opening pattern/edge/model/order identity. The association stores provider position ID, instrument, side, actual provider quantity, confirmed protective stop, full provider position snapshot, observation timestamp and lifecycle status. The exact `InstrumentWorkerKey` is started through the database-backed supervisor (which restores its persisted worker checkpoint) and `OpenTradeTiming` is installed only from the durable association.

At Axum startup, before scanner startup, Qoin scans active and previously unverified associations, resolves and authorizes the exact owner-scoped account adapter, and requires a fresh provider inventory record matching provider position ID, instrument, side and confirmed stop. Missing or unavailable provider positions are marked `provider_position_unverified` and are not resurrected from MongoDB alone. Provider-unavailable recovery is deferred rather than fabricating a position.

Regression coverage added for exact provider identity, owner/account mismatch, instrument/side mismatch, stale snapshots, missing stops and zero quantity. Existing execution lifecycle tests cover partial fills, duplicate execution-report replay, rejected remainders and filled acknowledgements without reports. MongoDB concurrency/restart and live provider adapter integration tests have not yet been demonstrated passing. A persistent Live exit supervisor now polls active associations, evaluates the exact instrument worker's timing exit requirement, persists a unique `live_timing_exit_instructions` record before dispatch, and calls the shared owner-scoped close service with the expected instrument identity. The instruction is idempotent across replicas and restarts. A close is completed only after fresh provider inventory confirms the exact position is absent; terminal rejected/cancelled/expired close orders may be retried with a new idempotency key up to the bounded attempt limit, while unknown/pending outcomes are reconciled without blind resubmission. Multi-replica supervisor races, asynchronous provider rejection, partial-close lifecycle and full broker sandbox verification remain acceptance-test requirements.


## Provider-native Live position correlation and Adaptive Timing exits — 2026-12-28

### Provider fill identity contract

`BrokerExecutionReport.provider_position_id` is an optional, serde-defaulted field. It is persisted in `broker_execution_events` and included in the immutable execution replay fingerprint. The opening association gate requires every durable execution report for the order to carry the same non-empty native position ID, and requires that exact ID to equal the ID in a fresh provider `open_positions` snapshot for the same owner-authorized broker account, instrument and side. A missing ID, differing IDs, ambiguous position inventory, stale snapshot or mismatch leaves the association unregistered. It does not infer a position from a receipt, order ID, execution/deal ID, client ID, ticker or symbol/side pair.

Provider adapter evidence reviewed:

- Exness copies only the explicit deal `position_id` field. It does not substitute the deal ID or operation ID. Missing `position_id` means no association.
- Alpaca fill activities expose order IDs but no position ID. Its order and position resources expose an asset UUID that is reused for later net-position lifecycles, so it is not a unique position-lifecycle identity. The adapter keeps `provider_position_id=None` and Adaptive Timing association pending.
- Binance USD-M `userTrades` does not expose a documented immutable position resource ID; `positionRisk` exposes symbol/position-side slots. The adapter now emits `None` for every fill rather than trusting an undocumented `positionId` extension or synthesizing the slot key. Adaptive Timing association remains pending for this provider.
- cTrader's native Order Details deals expose `positionId` and the adapter normalizes it, but cTrader Live submission remains disabled. IG's `/confirms/{dealReference}` exposes `dealId` for a single accepted opening deal and the adapter normalizes it, but IG Live submission and full order reconciliation remain disabled. Binance Spot and COIN-M execution capabilities remain disabled. These disabled paths cannot create Live associations.

### Durable worker and exit behavior

The server-side Live timing supervisor is started during Axum initialization, independently of scanner startup and client connectivity. Each pass re-authorizes the exact owner/account adapter, retrieves fresh provider position inventory, validates provider identity/instrument/side and the confirmed stop, and refreshes the durable association using its fencing generation. A fresh inventory proving the provider position absent marks the association closed externally; identity mismatches are quarantined instead of being mapped to another position.

The supervisor installs `OpenTradeTiming` from the durable provider-confirmed association and asks the exact owner/broker/account/instrument worker for the opening-edge exit decision. If the actor cannot be started or is fenced by another worker lease, it evaluates the durable worker checkpoint through `timing_exit_required_from_checkpoint`; missing/corrupt timing state or a stale checkpoint fails closed for risk reduction. This fallback is read-only and does not acquire or bypass a worker lease.

Exit instructions are keyed by owner + broker + account + provider position + opening edge. Their close idempotency key is a deterministic SHA-256 digest of the same identity. The supervisor calls the existing `close_live_position_for_owner` service boundary, which rechecks account ownership and active credentials, obtains fresh provider inventory and accounting inputs, reserves the existing position-operation ledger, and preserves provider close reconciliation. Accepted/uncertain instructions are reconciled from provider inventory and are not blindly resubmitted with a new key. Scanner failure and client disconnection are not prerequisites for this server-side loop; the close service does not apply new-entry kill switches to risk-reducing closes.

### Evidence and remaining verification

Implementation commits on `master` include:

- `cdfe97ff232222d50d0cc1e1587e2bcdf3be6940` — optional provider-native execution position identity, provider extraction and strict association correlation.
- `977d5eba1b8beb87c60dd18bcd36d4cd9db3c3b9` — durable worker-checkpoint exit evaluation when the actor/lease is unavailable.
- `c4c4545ac8aa361fbdcad74f9389bdd63f473c2f` — owner-authorized fresh-position reconciliation, association refresh and deterministic edge-scoped exit instructions.
- `9309290aacbca78fbabf1237dce85a98ff9b40bf` — Exness native-ID extraction tests and an ignored disposable-MongoDB test for unique identity, owner/account separation, fencing conflicts and restart reads.

The unit tests assert that all fills must carry the same explicit native position ID and that missing/mismatched IDs do not authorize association. The MongoDB integration test is ignored unless `QOIN_TEST_MONGODB_URI` points to a disposable MongoDB instance. These tests have not yet been demonstrated passing in CI. Provider-backed live integration, end-to-end partial-close settlement, replica takeover under actual concurrent workers, and provider stop-modification confirmation still require CI/provider integration evidence. Do not claim the complete Live lifecycle is verified until those tests pass. No provider evidence is fabricated.


### Follow-up: partial-position observation and retry fencing

The exit supervisor now records provider-observed quantity changes on the durable association without assigning an unverified cause. For an accepted close whose position remains open, it stores the fresh remaining provider quantity and marks whether a decrease was observed. It does not treat a quantity decrease alone as a settled fill or financial settlement. A new close attempt is created only after the prior close order reports a definitive rejection and the existing close-operation ledger reports `provider_rejected`; cancelled, expired, filled, partial or unresolved outcomes are not overlapped with another close. Retry idempotency keys are deterministic SHA-256 identities scoped by owner, broker, account, provider position, opening edge and retry ordinal. This deliberately favors reconciliation over duplicate or overlapping close requests.

Evidence commit: `43fd207b90c75abd0ae35f1866d236b6ba2f9d92`. The provider quantity-change metadata and retry gating have not yet passed the exact-commit CI run or a live provider partial-fill integration test.


The immutable execution replay fingerprint now also has a regression assertion proving that adding/removing `provider_position_id` changes the fingerprint (`89eb89a75772be0e9fadb02ca2791c0ae3d97d43`). This is code-level test coverage, not a claim that the test has passed CI.


## Native provider correlation and settled Live exit gate — 2026-12-28

Provider fill association is fail-closed. `BrokerExecutionReport.provider_position_id` is copied only from an explicit provider-native identifier on the execution record; it is never inferred from symbol, order ID, client ID, deal ID, or side. Every relevant fill must carry the same ID and a fresh owner-authorized position inventory row must expose that exact ID.

| Provider | Current evidence and association status |
| --- | --- |
| Exness | Deal execution has explicit `position_id`; association is supported only when all durable fills and fresh inventory agree. Missing IDs remain pending. |
| Binance USD-M | `userTrades` provides order/trade IDs, symbol and `positionSide`, but no documented immutable position resource ID; `positionRisk` is a symbol/position-side slot. Reports emit no provider position ID and association remains pending. |
| Alpaca | Fill activities expose order IDs, while order/position resources expose asset UUIDs and symbol-addressed net positions; they do not expose a unique position-lifecycle ID or a fill-linked position ID. | Unsupported for durable Adaptive Timing association. Adapter keeps `provider_position_id=None`; asset UUID is not promoted because it is reused across position lifecycles. |
| IG | `/confirms/{dealReference}` exposes the accepted opening `dealId`; adapter normalizes only one accepted `OPENED` deal and copies its exact native ID. Confirmation is transient (one-minute window), not durable history. | Native confirmation parsing is implemented, but late/restart recovery, `submit_order` and full order reconciliation remain disabled; no IG Live entry can currently create an association. |
| cTrader | Adapter queries native Order Details (2181/2182); returned deals expose `dealId`, `orderId`, `positionId`, filled volume and execution time. Normalized fills copy the exact `positionId` and validate account/order identity. | Native fill correlation is implemented and tested, but Qoin Live opening association remains unavailable because `submit_order` is explicitly unsupported. |
| Binance Spot | Spot balances are not position resources; no native position identity/inventory contract. Not eligible for Adaptive Timing position association. |
| Binance COIN-M | Account authorization and live trading remain unsupported/research-only. Not eligible for Live association. |

The Live timing supervisor now distinguishes provider inventory absence from financial completion. An absent position does not complete the instruction or close the association until the exact owner-scoped `broker_position_operations` record, reconciliation status, accounting status and embedded execution reconciliation all report `settled`. Otherwise it remains `reconciliation_required`.

Before dispatching another close, the supervisor checks for another close operation on the exact owner/broker/account/provider-position identity. Any prior operation not terminally `settled` or `rejected` blocks dispatch. Initial and retry idempotency keys use deterministic SHA-256 over owner, broker, account, provider position, opening edge and retry ordinal, stable across processes and restart.

The existing close reconciler remains responsible for provider order status, execution reports, provider quantity convergence, fill accounting and settlement ledgers. Position disappearance is not treated as a fill or settlement event. Quantity changes are provider observations until execution and settlement evidence reconcile them.

Unit tests cover the settled-operation gate, provider absence with pending accounting, and deterministic idempotency key stability. The MongoDB identity/fencing/restart test remains ignored unless `QOIN_TEST_MONGODB_URI` points to a disposable database and has not been demonstrated passing. Simultaneous supervisor contention, full MongoDB lifecycle/settlement tests and live provider partial-close tests remain unverified. No full lifecycle completion claim is made until those integration tests pass. Implementation evidence: `755fb46b34acb066a2d75559c5649e5be49690a0`.


### Additional lifecycle hardening — 2026-12-28

- The supervisor's provider-position-absent path now also checks the exact close-operation ledger. If the operation exists but is not fully settled or definitively rejected, the association remains active and the instruction remains `reconciliation_required`; the worker timing link is not cleared. Provider absence plus a settled close is classified `closed_by_timing`; absence without a close operation or after a definitive rejection is classified as an external close.
- A residual position can receive another timing close only when fresh inventory still shows that exact position and the preceding close operation has a settled execution/accounting record. Retry count remains bounded; unresolved or failed settlement does not create a new broker close.
- Position-close reconciliation now revisits incomplete/accounting-pending statuses instead of only dispatching/unknown/accepted states. This allows provider execution and settlement reconciliation to continue after a partial close or accounting failure.
- Added unit assertions for absent-position settlement gating, residual-close gating, deterministic retry identities, and the reconciliation status allowlist. The ignored MongoDB association test also races eight concurrent insertions against the unique owner/broker/account/provider-position index and requires exactly one winner.

Evidence commits: `6d26d0afa48adf0519631cad73d2d86d0088193a` (settlement-aware absent-position lifecycle), `18a5ffd80b54128d5ff9af6575adccbe20ebee68` (absent-position and residual-close assertions), `dfac1ea7caf4929a0693dcf8a842e53bf77b7f49` (revisit incomplete close accounting), `495dfc3d54e6094b399a0d36af533bd4cbb4377c` (concurrent association test). GitHub Actions for the exact latest source SHA are queued; no test pass is claimed. The MongoDB lifecycle test remains ignored unless the disposable integration URI is provided.


This earlier asset-UUID correlation attempt was superseded and reverted. Alpaca `asset_id` identifies the tradable asset/net-position slot and is reused when a later position is opened in the same asset; it is not a unique position-lifecycle ID. Qoin therefore does not copy it into `provider_position_id`. Alpaca fill activity carries `order_id` but no position ID, so Live timing association remains unsupported until the provider exposes a unique lifecycle position identity or equally strong fill-linked native evidence.

Evidence commit: `ea0aa4ba0c0f5d563e32381f7a409ca7c03eaa94`; native asset ID parser and position snapshot assertions: `613c263306cc56cd9af9f756bf8c41e85ad8ffc2`. These code tests remain subject to exact-head CI; no passing run is claimed.


The asset UUID correlation tests belong to the superseded implementation and do not establish Live position identity. Current adapter behavior emits `provider_position_id=None`; the shared association gate rejects that evidence. Exact-fill tests still require every confirmed report to carry the same explicit provider position ID. CI for the final repository head remains pending; no test pass is claimed.


### cTrader native deal correlation — 2026-12-28

The cTrader adapter now calls `ProtoOAOrderDetailsReq/Res` (payloads 2181/2182) for a specific numeric order ID and validates returned account and order identities. It normalizes only positive-volume FILLED/PARTIALLY_FILLED deals, preserving the provider's `dealId`, `orderId`, `positionId`, `filledVolume`, `executionTimestamp` and execution price. Position ID is copied directly from the native deal record. Volume is converted with the selected instrument's verified contract multiplier; cumulative quantities include earlier deals even when a later time window is requested. Missing/mismatched identity, account/order mismatch, invalid status, volume or price fails closed. Tests cover partial fills, cumulative quantity, time-window replay and mismatches.

The cTrader API defines a deal as carrying its unique `dealId` and source `positionId`; order details returns all deals created by the specified order. See [cTrader Open API Model Messages](https://help.ctrader.com/open-api/model-messages/) and [cTrader Open API Messages](https://help.ctrader.com/open-api/messages/). This does not enable cTrader Live entries: `submit_order` remains unsupported until attached protection, durable idempotency and full execution recovery are implemented. Code evidence: `8d1aa1cd0cff3dc0e035606d4795294b2370798d`, `20620cbeae83ed86ded07ddb336a72ac0dde8005`, and `34ddad8c9e7f158143f1d8edb70c4a096cff71ba`.


The cTrader adapter also advertises `execution_history=true` only after implementing the native order-details deal path. Its Live entry capability remains disabled; native fill history does not itself authorize Qoin Live opening associations. Capability evidence: `c6031e0bada99d2402d2a96a6218dfdf1e3f2861`.


### Replica dispatch and worker-loss integration coverage — 2026-12-28

The ignored disposable-MongoDB timing association integration test now also races two supervisor claims against one durable exit instruction and requires exactly one dispatch-lease winner, rejects duplicate instruction identity, simulates lease-expiry takeover by a recovery replica while preserving the original idempotency key, and reads the recovered instruction through a newly constructed MongoDB client. It also calls the durable checkpoint fallback without a worker actor or scanner lease; missing checkpoint timing state returns the fail-closed risk-reduction decision. These assertions are present in code but remain unverified until the MongoDB integration workflow runs with `QOIN_TEST_MONGODB_URI`. Evidence commit: `88d0540c99aad736c9f5b1b0978b7896df2f6ae3`.


### Provider support and lifecycle verification correction — 2026-12-28

The provider matrix is capability-gated, not a claim that every connected market-data adapter is Live execution-ready. Alpaca fill activities lack a unique position-lifecycle identity; its asset UUID is reused for the net-position slot, so the adapter emits `provider_position_id=None`. cTrader exposes a native `positionId` in order-detail deals, but its order submission remains disabled. IG's `/confirms/{dealReference}` exposes a native `dealId` for one accepted `OPENED` deal; Qoin validates the exact reference and single affected deal, but IG Live submission and full order reconciliation remain disabled. Binance Spot and Binance COIN-M explicitly disable execution. Binance USD-M `userTrades` has no documented immutable position resource ID corresponding to `positionRisk`; the adapter deliberately leaves `provider_position_id=None` and will not accept an undocumented field or derive identity from symbol/positionSide. Native report extraction exists for cTrader and IG confirmations, but only an adapter with enabled Live order submission, complete execution history and verified position inventory can create a Live association; currently that applies to none of those three adapters.

The timing close completion gate was strengthened: a close is settled only when the operation and reconciliation/accounting statuses are settled, the provider position quantity converged, at least one execution fill is recorded, and the durable settlement document is present. Partial fills, missing fill evidence, position mismatch and settlement-ledger failure cannot authorize a residual close. Code commits: `00132d1089df2abab3beb181521bf259bfd12ba5` (Binance USD-M identity fail-closed and strict settlement evidence) and `08017f8ee40bfdbd8568a56fcd44b217ff46c801` (MongoDB execution deduplication, concurrent supervisor lease, partial-close and settlement-failure fixtures).

The MongoDB integration test remains explicitly ignored unless `QOIN_TEST_MONGODB_URI` points to a disposable database. Its added scenarios exercise persisted unique execution identity, account isolation, partial-close/settlement-pending states, settled residual eligibility, duplicate exit IDs, two-replica dispatch contention, lease takeover and restart reads. These are MongoDB primitive/invariant tests, not a real broker sandbox lifecycle test. No passing integration or CI result is asserted here.


### IG native deal confirmation correlation — 2026-12-28

IG Labs documents `GET /confirms/{dealReference}` as returning `dealReference`, native `dealId`, `dealStatus`, opening/close status, direction, epic, size, execution level and transaction date. Qoin now requests that exact confirmation using the recorded deal reference and normalizes an execution report only when the response reference matches, the provider confirms `ACCEPTED` + `OPENED`, the date/size/level are valid, and any returned `affectedDeals` list contains exactly that one native deal ID. Missing IDs, rejected/unknown states, multiple affected deals or reference mismatch do not create a position association. IG's Live order submission and full order reconciliation remain disabled, so this is native identity extraction support, not a claim of IG Live readiness. Implementation and tests: `2db95e09f0ea88c4216d4d1d30fb327e3548a558`, hardened path validation: `24ce915dc6fa041d051db1dc63a6af84e5fae4ef`. Provider contract: [IG deal confirmation](https://labs.ig.com/reference/confirms-deal-reference.html).

Binance USD-M's official `userTrades` response fields include `orderId`, trade `id`, `symbol` and `positionSide`, but no immutable position ID. Its position inventory is symbol/position-side based. Qoin therefore deliberately emits no `provider_position_id` for USD-M fills. See [Binance USD-M Account Trade List](https://developers.binance.me/en/docs/catalog/core-trading-derivatives-trading-usd-m-futures/api/rest-api/trade).


### Alpaca position identity limitation — 2026-12-28

The attempted Alpaca `asset_id` correlation was deliberately reverted. Alpaca order and position resources expose an asset UUID, but that UUID identifies the tradable asset/net-position slot and is reused when a later position is opened in the same asset; it is not a unique position-lifecycle ID. Fill activities carry order IDs but no position ID. Using `asset_id` as the durable provider position ID would conflate separate position lifecycles and violate the association identity requirement. The adapter therefore retains the symbol-addressed position locator for ordinary inventory/close operations and sets normalized fill `provider_position_id=None`. Alpaca Adaptive Timing association remains pending/unsupported until the provider exposes a unique lifecycle position identity or an equally strong provider-native correlation contract. No ID is inferred from the ticker or order ID. Reversion evidence: `ca1768052dbd1872aa5ce37e675bcd4be620b4c7`.


### Replica and association fencing — 2026-12-28

The Live timing supervisor now uses a monotonic `dispatch_generation` in addition to the bounded dispatch lease. Every post-claim instruction write is filtered by the generation claimed by that replica; a late response from a previous replica cannot overwrite a successor's state after lease takeover. Association refresh, identity quarantine, absent-position closure and post-dispatch lifecycle transitions also compare-and-set the observed `association_fencing_generation` and increment it on successful transition. The MongoDB integration fixture races two replicas, expires and takes over the lease, verifies the stable idempotency key survives restart, and asserts an old generation cannot update the instruction. Evidence: `1f221fde5667d867584e36906abeba723740638f` (dispatch fencing), `16bb97457d8835088b4f8375be2cb56674b513bf` (stale replica integration assertion), and `68ef477a29343a1a790743b54e9d6e824aa695c8` (association lifecycle compare-and-set fencing).


IG confirmation is not durable history: the official `/confirms/{dealReference}` endpoint is intended for confirmations not received through streaming and is only available for a short window (IG documents a one-minute confirmation availability window). Therefore the adapter's one-deal parser can copy an explicit native `dealId` when the confirmation is still available, but it cannot independently recover a lost/late confirmation. The adapter does not advertise durable execution-history capability, and IG Live entry/order reconciliation remains disabled. See [IG confirms endpoint](https://labs.ig.com/reference/confirms-deal-reference.html) and [IG trade confirmation guide](https://labs.ig.com/trading-basics.html).
