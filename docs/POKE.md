# Qoin Poke

Poke is Qoin's user-facing live-market-data research mode. It runs a server-side simulated account against incoming market events and never submits broker orders. Deterministic event replay remains internal infrastructure for debugging, recovery and parity work; it is not the user-facing Backtest product.

## User workflow

1. Configure one or more simulated instrument accounts with the exact engine symbol, venue ID, quote currency, starting cash, trade notional, fees, slippage and optional protective stops.
2. Start Poke. A zero `session_minutes` value means continuous operation until the user explicitly stops the session. A positive value is an optional session cap, not an edge lifetime.
3. Pause blocks new entries and freezes new Adaptive Mechanics decisions while preserving the account and worker lease. Accepted provider events continue reaching the paused worker so pending entry orders are cancelled and protective/reduce-only exits can execute using observed liquidity. Resume continues the same session; a cancelled entry cannot reappear. Stop ends the session, fences its worker and archives its final snapshot.
4. Disconnecting the web or mobile client does not itself stop the server-side session. The client polls the owner-scoped status API when connected again.

Poke controls are available in the web Archive workspace, desktop/Tauri shared web workspace and React Native dashboard. Web and React Native start/resume also ensure the authenticated Scanner is running; failed Scanner startup rolls back the new/resumed Poke lifecycle. Stopping Poke does not stop the independently controlled Scanner or shared market-data infrastructure.

## API

The public Drogon gateway exposes owner-authenticated endpoints:

- `GET /api/v1/poke` — simulated session snapshot. For an authenticated owner who has not started Poke yet, this returns a canonical inactive snapshot (HTTP 200, no cycle, no accounts) rather than a 404, so web and mobile can hydrate configuration before the first run.
- `GET /api/v1/poke/config` and `PUT /api/v1/poke/config` — operating-cycle and simulated account configuration.
- `POST /api/v1/poke/start`, `pause`, `resume`, `stop` — lifecycle controls.
- `GET /api/v1/poke/history` — persisted decision and completed-trade history.
- `GET /api/v1/poke/runs` — archived session snapshots.

Axum registers matching private `/internal/poke` routes. The gateway forwards requests; it does not calculate decisions or execute orders.

## Persistence and safety

MongoDB is authoritative for owner-scoped Poke state and history:

- `operating_cycles` — cycle configuration, lifecycle and phase evidence.
- `paper_sessions` — active simulated account ledger and event watermark.
- `paper_session_decisions` — insert-once owner/cycle/instrument/event decision records.
- `paper_session_trades` — insert-once owner/cycle/instrument/exit-event trade records.
- `paper_session_runs` — final session snapshots, unique by owner and cycle.

The backend reports `live_execution_enabled: false`. Poke uses the simulated ledger and has no broker order-dispatch path. Live trading remains a separate, independently authorized workflow. Pausing or stopping Poke does not call scanner stop APIs or stop shared market-data infrastructure.

Global and card Poke callbacks serialize each session's event decision and durable account checkpoint through the corresponding in-process session cache lock. MongoDB lifecycle predicates and worker fencing remain the cross-replica authority. A paused session retains its worker lease for protective processing; a stopped or superseded generation is fenced.

Simulated execution supports observed two-sided quotes and depth-aware fills, including partial entries/exits, weighted average fill prices, fee allocation, pending market-data/latency/liquidity states, explicit cancellation/expiry/rejection states, and optional stop-loss, take-profit and trailing-stop exits. Protective exits use the same simulated liquidity path and are evaluated from later provider observations. Configurable execution latency and maximum order age are persisted with stable order identities. The bounded order ledger and account snapshot are restart-safe. These are simulated fills only: there is no broker order dispatch and no claim of exchange-side reconciliation.

## Integration boundary and outstanding acceptance work

The live event-ingestion path evaluates a separate adaptive learner inside each matching owner-scoped Poke instrument account. The account owns its variable relationships, directional weights, forward-outcome queue, edge lifecycle, timing calibration and latest decision. Poke simulated entries/exits use only this Poke-owned decision; if its decision is absent, stale or not independently eligible, the execution action is neutral. The shared Live signal is never used as a Poke execution fallback. The same provider event is used as input, but mutable learning state is not shared. The durable account checkpoint includes this learner state, and startup restores active owner-scoped sessions before scanner startup.

The complete Poke acceptance path still requires:
- complete provider catalogue/coverage integration and interruption/reconnect recovery across scanner replicas; accepted canonical provider events are routed to the exact owner/session/instrument worker, but end-to-end recovery still needs verification;
- Scanner discovery does not create paper accounts or authorize simulated execution. Legacy scanner-born sessions that used synthetic `qoin-scanner-<scanner_id>` owners and hard-coded account assumptions are retired and their virtual workers are fenced. Market-wide Poke decisions are processed only through the authenticated owner's active `paper_sessions` configuration; an instrument absent from that owner's explicit account configuration remains research-only. The global Scanner can continue discovering and evaluating instruments, but it must not invent owner, account, capital, fee, slippage, quote-currency or activity-unit values.
- Instrument-card Poke now follows the same causal timing bridge as AppHeader Poke: it creates a prediction only from that card session's own eligible adaptive decision and exact completed activity bar, then attaches it to the card's virtual worker after the card ledger checkpoint. The worker scores it only after a later provider activity bar. The spread-only cost remains explicitly unverified and cannot authorize Live execution.
- automatic Poke-owned timing prediction creation is now connected to the exact completed provider activity bar: it uses the session's own validated edge, directional calibration, reference price and causal label horizon, then checkpoints into the virtual worker and scores only after a later bar; the spread-only transaction-cost estimate is deliberately marked unverified, so it cannot authorize an entry or be promoted as Live evidence. Full restart/concurrency acceptance and verified provider transaction-cost integration remain outstanding;
- the Rust suite now contains a full simulated entry/exit lifecycle scenario that resumes the same partial entry and exit orders across serialized-session recovery, then verifies the closed position, fees, realized P&L and unique order ledger. A separate execution test proves Poke follows only its own adaptive action and fails closed when that decision is absent. These tests have been added but not run; Axum–Drogon–MongoDB provider-event/order accounting and concurrent delivery still require final integration verification;
- Poke-versus-Live parity, no-real-order, restart recovery, fencing and multi-user isolation tests on the exact final master head;
- verified React web, React Native, Tauri, Axum, Drogon and MongoDB integration runs.

A Poke route, UI control or passing compile alone is not completion evidence. Record exact GitHub Actions run and job results in `HANDOFF.md`.


## Instrument worker ownership and recovery

Each configured Poke venue/instrument receives a dedicated instrument-worker actor keyed by
authenticated owner, venue, a virtual `poke:<cycle-id>` account namespace, and instrument.
This namespace cannot collide with a funded broker account. Starting or resuming Poke
establishes the MongoDB worker lease; the actor renews its fenced lease heartbeat while the
server is running, independently of browser/mobile connectivity. Startup recovery restores
active Poke sessions and reacquires their worker leases before scanner ingestion begins.
Pausing retains that session's worker lease and heartbeat so accepted provider quotes can continue to drive protective and reduce-only exits. The paused paper ledger rejects new Scanner entry instructions and freezes new Adaptive Mechanics ticks; pending BUY orders are cancelled immediately. Resume reuses the same owner/session/instrument worker lease.
Stopping archives the session and releases only that session's worker leases.

Accepted provider events are also routed to the exact Poke worker. Only provider-native
trade/tick events advance its tick-count timing stream; book quotes are not fabricated as
trades. The worker checkpoint stores compact timing/learning state and event watermarks,
not raw market ticks. Worker lease acquisition, renewal, checkpoint writes, and stop actions
are owner/session/instrument scoped and protected by fencing generations.


## Simulated order lifecycle

Poke records owner/session/instrument-scoped simulated order transitions alongside each
decision. Orders move through pending-market-data, pending-latency, pending-liquidity,
partially-filled, filled, cancelled, expired, or rejected states. Observed ask-size caps buy fills and observed bid-size caps sell fills;
remaining quantities stay pending and can fill on later provider events. Entry fills are
aggregated into the open position at a quantity-weighted price with allocated entry fees.
Partial exits reduce the position and allocate entry fees proportionally; the residual order
remains pending. Protective exits use the same depth-aware path. Invalid depth is treated as
zero available liquidity, not unlimited liquidity. Fill price, fees, requested/filled/
remaining quantity, and reject reason are persisted in the Poke decision history and latest
account snapshot. This simulated ledger is never passed to broker order adapters.


## Multi-replica ownership and checkpoints

A Poke event is processed only by the replica holding the exact current worker lease and
fencing generation. A stopped session fences its worker lease records across replicas;
heartbeat renewal and provider-event processing stop when that fence changes. A stale
local actor terminates and cannot write another checkpoint. If a different healthy replica
owns the worker, other replicas do not advance that instrument's Poke learner or ledger.

MongoDB persistence is instrument-scoped: an event updates only its exact
`accounts.<venue::symbol>` subdocument. Lifecycle metadata updates do not replace other
instrument accounts, and a checkpoint requires the same active cycle ID. This prevents
concurrent updates for different instruments from overwriting one another and prevents
late events from resurrecting a stopped/replaced session. Poke snapshots and archives read
the authoritative persisted session rather than relying on a possibly stale replica cache.


## Simulated order lifecycle

Each Poke account retains a bounded, restart-safe order ledger (latest order plus the
most recent 100 unique order IDs). A pending order keeps its original ID across missing
quotes, partial fills, restart recovery, risk cancellation and protective exits. Partial
fills update the same order record: cumulative filled quantity, weighted average fill,
cumulative fees, original requested quantity and remaining quantity are preserved.
Opposite signals, risk rejection and protective stops produce explicit cancellation
records for any unfilled remainder. Insufficient cash/quantity and engine risk gates
produce explicit rejected orders. Orders never reach a broker or a live execution adapter.

The account snapshot API exposes the bounded order history, and both web and mobile Poke
surfaces show recent lifecycle state. Position residuals below the configured quantity step
are retained rather than silently erased.


### Latency and order expiry

Each simulated instrument account accepts optional `execution_latency_ms` (default 0) and
`max_order_age_ms` (default 60 seconds). A new order with nonzero latency remains in
`pending_latency` until a later provider event reaches its eligible timestamp. Orders
waiting for market data or remaining depth keep their original order ID and eligibility
time. If the maximum age elapses before the remaining quantity can execute, the order
transitions to `expired` and no further fill is permitted. Protective exits retain their
own order identity and are not silently merged into a prior entry order.


## Integration verification contract

The Axum-Drogon-MongoDB integration workflow now runs two independent Axum
replicas against one disposable MongoDB instance. It exercises two authenticated Poke
owners, verifies separate virtual-account worker leases and provider-event fan-out into
both owner-scoped paper ledgers, fences one owner's workers while the other remains active,
and checks resume with a newer fencing generation. A third active cycle is kept across
Axum restarts, paused on replica A, resumed on replica B, and fed a provider event on B
before terminal stop. The assertions also verify that Poke snapshots continue to declare
`live_execution_enabled=false`. The workflow disables all broker execution paths before
starting Axum; no real broker orders are part of this test.


Poke worker timing units are not user-selected or defaulted by the client. Before
configuration is saved or a worker lease is acquired, the backend resolves the exact
provider/native symbol from the canonical validated `market_instrument_definitions`
registry. Forex uses provider tick events. Other supported classes require the
provider-published positive `activity_threshold`; no order-quantity increment is used
as a substitute. The resolved unit and threshold are passed into the exact owner-scoped
worker actor and persisted in its checkpoint. Missing, stale, malformed or mismatched
metadata blocks execution with an explicit reason.


Each persisted Poke decision is materialized from that account's own adaptive vector,
feature values, schema fingerprint, and decision vector. It does not copy Live directional
features or directional rejections. Only the shared hard spread-presence, spread-width,
and spread-freshness gates are reused; missing or stale spread evidence still blocks a
simulated order.

### Poke-owned activity-bar timing bridge

Each Poke decision can now produce a timing draft only when the same owner's edge is validated, its direction-specific calibration has matured, the matching pending outcome is present, and the worker reports the exact completed activity-bar sequence and timestamp. The Poke account checkpoint is persisted before the draft is written directly to that virtual worker's MongoDB checkpoint, preventing a worker prediction from getting ahead of its owning learner state. The draft does not enter the funded-account Live timing outbox. Later provider activity bars mature the prediction through the worker's causal scoring path. The current Poke cost input is the observed spread estimate and is explicitly marked `transaction_cost_verified=false`; this supports research calibration only and must never satisfy the Live entry gate. Poke-to-Live promotion remains blocked until broker/provider transaction costs are independently verified.


## Scanner discovery and paper-account authorization

The market-wide Scanner is a discovery and signal source, not a paper-account factory.
It may discover provider instruments and maintain scanner coverage, but it cannot create
an owner identity from a scanner ID or infer a paper account's capital, trade notional,
fees, slippage, contract metadata, quote currency or activity-bar threshold. A Poke
simulated order is permitted only when the authenticated owner's active paper session
contains that exact provider/instrument account and its validated configuration. The
owner-scoped session creates the corresponding virtual worker namespace
`poke:<cycle-id>`; that namespace is tied to the authenticated owner and configured
provider/instrument and cannot be substituted for another owner's session. Discovered
instruments without explicit owner configuration remain non-executable until configured.

Legacy `scanner:` sessions are stopped, archived with a retirement reason and have
their exact virtual worker leases fenced. Instrument-card Poke remains independent
under `card:` session keys. AppHeader Poke remains the owner-scoped global session
under `active`; its worker leases and paper ledger are the only authority for global
Poke simulated execution.


## Owner-configured paper accounts and provider-derived activity

Global Poke configuration is resolved against the canonical `market_instrument_definitions`
registry before it is saved or started. The registry record must be current, marked
`TRADING`, marked `canonical_definition_validated`, deserialize as a valid
`InstrumentDefinition`, and match the exact provider/native symbol. Quote currency,
contract multiplier and quantity step are taken from that validated definition rather
than guessed by the client. Forex timing uses provider tick events. All other supported asset classes require an
explicit positive `activity_threshold` in the validated provider instrument definition,
expressed in the provider's completed-bar volume units. Order `quantity_step` is never
used as a volume threshold. If the provider does not publish a valid threshold, Poke
execution is blocked with a metadata-specific reason until the provider catalogue is
updated; no value is guessed. Each worker remains isolated by owner, provider, virtual
Poke session and instrument. Unsupported inverse/face-value contracts fail closed until
the paper ledger implements their accounting convention.

Instrument-card Poke no longer creates an account with hard-coded capital, notional,
fees, slippage, quote currency or tick timing. It reuses only the authenticated owner's
saved configuration for the exact provider/instrument, then independently starts its
own durable card session and worker leases. If the owner has not configured that
instrument, or provider metadata is missing/stale/invalid, card Poke is rejected with
an explicit execution-blocked reason. Card session lifecycle remains independent of
the global AppHeader Poke lifecycle.


### Scanner isolation hardening

The provider-event ingestion path no longer reads, learns for, or checkpoints legacy
scanner-born paper sessions. The legacy namespace is handled only by the retirement
supervisor, which stops persisted sessions and fences their worker leases. Market-wide
Poke decisions can be generated only by an authenticated owner's configured global
Poke session; instrument-card sessions remain separately owner-scoped. This removes
the retired scanner namespace as an event-processing or learning authority, not merely
as a worker-lease authorization.


## Explicit client configuration

The web and React Native Poke forms no longer prefill capital, notional, fees or slippage.
An owner must enter starting cash, entry notional, fee basis points and slippage basis
points explicitly; zero transaction cost is an explicit user-entered value, not an
implicit default. Quote currency, contract multiplier, quantity step and activity clock
are read from the validated provider instrument definition and are not client-authored.
The clients poll and re-read the owner-scoped configuration and paper-session snapshot
after a lifecycle mutation. They show success only when the authoritative backend state
confirms the requested start, pause, resume or stop transition.


### Provider contract fingerprint and expiry revalidation

Every saved Poke account now carries a SHA-256 fingerprint of its complete validated
canonical provider instrument definition. Worker lease acquisition re-resolves that
definition and requires an exact fingerprint match, so changes to market class,
currencies, contract multiplier, quantity increment, activity threshold, expiry,
settlement or other contract terms invalidate the saved worker configuration. The
resolver also checks that the instrument remains tradable at the current UTC time;
expired derivatives cannot start or resume a Poke worker. Reconfiguration is required
after any canonical provider contract change.


## Provider funding-cost accounting

Poke paper accounts persist the provider cost schedule, funding interval, account
cost overrides, cumulative signed funding paid/received, and a bounded event-keyed
funding ledger. Provider funding events use the observed funding rate and settlement
mark; historical Binance funding observations represented as `mark_price` events are
recognized by their `funding:` event identity. When the configured provider schedule
is explicitly Assumed, Poke accrues the assumed per-interval rate only after an
interval has elapsed and records the assumption source. Positive amounts are payments;
negative amounts are credits. Cash and realized P&L are updated when funding is accrued,
and partial exits allocate accrued funding proportionally into each closed trade's net
P&L. Account snapshots expose the funding schedule and funding-cost history, and the
web/React Native Poke ledgers display the cumulative amount and source/availability.

Poke rejects provider schedules that mark financing/funding unavailable and requires
a positive validated funding interval when funding applies. Exness financing/rollover
remains unavailable until an instrument-, account-, direction- and date-specific
provider schedule can be verified; those Forex Poke accounts are blocked rather than
assigned a zero swap. Inverse/face-value contracts remain blocked until their contract
accounting is implemented.

Unit tests cover assumed interval accrual, actual published funding-rate events,
settlement mark usage, signed funding accounting, invalid funding-event rejection and
serialized account recovery. These tests have been added but are **not yet reported as
passing**; exact-HEAD Rust and MongoDB CI verification remains pending.


## Authoritative instrument-card session discovery

- `GET /api/v1/poke/instruments` returns only the authenticated owner's active or paused instrument-card Poke sessions. It never returns another owner's sessions.
- Drogon proxies this endpoint to the Axum owner-authenticated `/internal/poke/instruments` handler. The handler reads MongoDB's authoritative `paper_sessions` records; it does not trust a process-local cache as the source of truth.
- React Native refreshes this list periodically so card status is restored after navigation, app restart or backend recovery. Individual card mutations are followed by a fresh owner-scoped card snapshot before success is displayed.
- AppHeader/global Poke and card Poke retain separate cycle IDs, session keys, worker leases and lifecycle controls. Stopping a card leaves the global session active.


## Scanner-owned Poke decision contract

- The accepted provider-event path now materializes an explicit `ScannerPokeDecision` from the exact owner/session Adaptive Mechanics result. The envelope carries a deterministic decision ID, authenticated owner, Poke cycle ID, venue, instrument, source event ID/time, bounded expiry, source label and the complete causal Adaptive Mechanics decision.
- Both AppHeader/global Poke and instrument-card Poke pass this envelope to the paper execution boundary. Production Poke entry/exit processing no longer accepts a bare Adaptive Mechanics decision; the former direct-injection entrypoint is test-only.
- Poke validates owner, cycle, venue, instrument, exact provider event ID/time, source and expiry before accepting the directional instruction. Missing or mismatched instructions become neutral and cannot open exposure. Existing account protective exits continue to run through the paper execution engine.
- The durable paper decision record now includes decision authority, Scanner decision ID, source event ID and decision timestamp so the entry/exit instruction can be traced to its causal Scanner output.
- Added Rust regression coverage for valid decision provenance, cross-owner and cross-session rejection, event mismatch, expiry and invalid source. These changes are committed for CI verification; no test pass is claimed until exact-HEAD workflows complete.


### Instrument-card learner staging and checkpoint correction

- Instrument-card Adaptive Mechanics now publishes its staged event identity and learner state into the owner/card session cache before card Poke execution consumes the Scanner decision. Previously the per-card decision map could contain a new result while the cached card session still held the prior event identity, causing the exact-event guard to neutralize the card decision.
- When a card learner checkpoint is due, the staged checkpoint is persisted to the exact owner and `card:<venue>:<symbol>` session before it is published to the cache. Global Poke and card Poke therefore use the same checkpoint-before-cache ordering.


### Forward-outcome maturation on neutral Scanner ticks

- Both global and instrument-card Poke now retain staged learner mutations when an accepted event matures prior forward outcomes but does not emit a new directional decision. When the adaptive checkpoint interval is due, the updated owner/session learner state is persisted before the staged cache is published.
- This prevents matured labels, calibration and edge-lifecycle updates from being discarded merely because the current Scanner output is neutral.


### Poke provider-event independence from Live

- The global and card Poke event handlers now run for accepted provider events regardless of whether the separate Live decision path produced a signal, closed a position, or held Live at WAIT. Operating-cycle observations remain gated by Live signals; Poke is not.
- The production paper-session API no longer accepts a Live signal or Live strategy version. Poke builds its own neutral/directional execution signal solely from the provider quote and the validated owner/session/event-bound Scanner decision. A missing decision remains neutral while existing protective paper exits continue to process.


### Scanner decision and execution provenance in account snapshots

- Owner-scoped paper account snapshots now expose the latest decision authority, Scanner decision ID/source event/time, directional action, decision or protective-exit reason, and last provider event ID/time. Older stored accounts deserialize with these fields absent.
- React web/Tauri and React Native Poke surfaces render the decision source, reason and event freshness alongside the account, order and cost ledgers. Persisted decision history also displays the causal reason and authority.


### Durable exit when a Poke entry edge is invalidated

- Each new paper position stores the exact Adaptive Mechanics edge ID that authorized its entry. When the same instrument's learner reports that edge as superseded, no longer validated, or no longer decision-eligible, Poke persists an `adaptive_edge_invalidated` exit intent in the paper account.
- The exit intent overrides a neutral/missing directional Scanner instruction only for the existing open position; it cannot create a new entry. It remains pending through quote gaps and insufficient observed bid depth, then retries against later provider liquidity using the normal simulated sell path.
- Full position closure clears the pending exit intent. The entry edge ID and pending exit reason are included in owner-scoped account snapshots and displayed in React web/Tauri and React Native.
- Added regression coverage for edge identity/status/eligibility changes, insufficient depth, pending exit persistence and later observed-liquidity completion. Exact-HEAD CI verification remains pending; this is not a claim that the test has passed.


### Configured account drawdown exit

- Poke accepts an optional owner-configured `max_drawdown_pct_limit` (strictly greater than 0 and at most 100%). An omitted value means no drawdown limit is assumed; no hidden/default risk threshold is invented.
- When observed account drawdown reaches the configured limit while a position is open, the account persists a `max_drawdown_limit` exit intent. The next observed provider quote drives the simulated exit; missing quotes and insufficient liquidity keep the intent retryable. Once flat, the same breached limit blocks new entries.
- Web and React Native expose the optional setting and the authoritative configured threshold. Snapshot tests verify that the threshold and pending exit state are returned.
- Regression tests cover exit execution, entry blocking and invalid configuration. Exact-HEAD CI is still pending; no test-pass claim is made.


### Session-stop handling with open paper positions

- Stopping a Poke session cancels any unfilled pending BUY entry order and records the cancellation reason `cancelled_by_session_stop`.
- An open position is not fabricated closed at a stale or missing price. Stop preserves the position and its exact entry-edge identity in the archived account, records a durable `session_stopped` exit intent unless a more specific risk/edge exit is already pending, and exposes that pending reason in the account snapshot.
- Existing pending SELL exits remain recorded as pending; no fill is claimed without a subsequent provider quote and observed depth. A stopped session releases its workers and does not stop the independent Scanner/provider supervisor.
- Regression coverage verifies pending-entry cancellation and that the open position remains explicitly open with an exit pending rather than a synthetic close.
