# Phase 5 — Position lifecycle and weighted decision handoff

**Status: IMPLEMENTED — position activation remains constrained by open blocker B-002.**

## Implemented

- The live state-paced decision path combines existing V1 engine scores using
  `entry_score = w_learned * learned_signal.score + w_live * live_signal.score`.
  Defaults are 0.20 learned / 0.80 live. The seven-force engine crate and its
  mathematics remain unchanged.
- The existing angular trigger is evaluated against the learned-state signal.
  The live signal contributes its scalar score only; it cannot replace the
  learned-state angular gate.
- Persisted decision records include learned/live component scores, weights,
  blended score, and angular-trigger trace.
- Position risk configuration has no inferred defaults. Stop-loss bps, maximum
  hold duration, daily-loss cap bps, relationship-decay angle, and size must be
  explicitly supplied together.
- The `/internal/events` handler loads an open position and evaluates hard
  risk on every accepted event, including events that do not close a five-minute
  window. Stop-loss and maximum-hold checks run before any model-derived exit.
- A hard-risk exit overrides an entry or model decision at the same event. It
  records the exit price, reason, timestamp, and window snapshot, then persists
  the position close and a decision-only CLOSE record.
- At completed-window boundaries, model exits use the learned-state signal and
  the stored `S_entry` snapshot. Opposite learned trigger is evaluated before
  relationship-angle decay.
- Eligible entry construction captures `S_entry`, the full ring snapshot,
  entry score, price, size, stop, and maximum hold. It rejects WAIT signals and
  incomplete/invalid snapshots.
- Position and decision writes use the checkpoint pending-marker recovery
  protocol. Startup recovery completes pending position persistence before
  serving events.
- The state-paced path is decisions-only: it does not call broker submission,
  does not create an order ID, and records `execution_authorized=false` /
  `broker_order_submitted=false`.

## B-002 activation constraint

The authoritative daily realized-loss bps source is still undefined. The live
handler deliberately supplies no fabricated value.

- Configured stop-loss and maximum-hold exits remain enforceable per tick.
- If neither fires and the daily-loss input is unavailable, the handler does
  not proceed to a model exit.
- New state-paced positions and model-derived exits remain disabled until the
  user defines the loss scope, denominator, aggregation/timezone, and source.
- No position sizing or daily-loss denominator is inferred from session PnL,
  broker equity, or unrelated account snapshots.

See `docs/state-paced-engine/BLOCKERS.md` — B-002.

## Verification

- Rust workspace run `48614634386` at branch head
  `74713d96fc9fd75dc77de340548515111379b8db` passed the state-paced
  `rustfmt --check`, `cargo clippy --workspace --all-targets`, and
  `cargo test --workspace` steps.
- Axum–Drogon MongoDB integration run `48614634226` passed against its
  disposable MongoDB service. It verified per-tick stop-loss closure, persisted
  exit reason/price/snapshot, the CLOSE decision, zero matching live orders,
  and zero live writes to legacy market events, market states, market vectors,
  trade decisions, and set-relation ledger.
- Unit tests cover learned-state entry snapshots, eight-valid-of-twelve
  eligibility, invalid snapshot rejection, hard-risk precedence, opposite
  trigger, relationship decay, hold behavior, and missing daily-loss fail-closed
  behavior.
- The integration test's hard-risk response assertion was corrected to inspect
  the nested `decision` object. Its Mongo fixture query was corrected to the
  canonical `decisions` and `live_orders` collections. No safety assertion
  was weakened or removed.
- The seven-force crate was not changed. No production database, broker
  credential, or real order was used.

## Remaining

1. Resolve B-002 before enabling new state-paced entries or model-derived exits.
2. Preserve the decisions-only mode and kill switch default; do not add broker
   submission to this phase.
