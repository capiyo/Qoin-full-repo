# Phase 9 — Growth guards and retention

**Status: IMPLEMENTED — Rust and Mongo integration CI verification pending.**

## Changes

- Active-session admission is now atomic under the session registry write lock. Per-symbol lock stripes still serialize same-symbol event updates; the registry lock prevents concurrent symbols from passing a stale count and exceeding `max_active_sessions`.
- A new session key reserves one slot before event processing; subsequent requests reuse that key. A capacity rejection does not insert a session, and stale sessions remain eligible for TTL-based pruning.
- Startup checkpoint recovery is also bounded: it reads at most `max_active_sessions + 1` unexpired checkpoints, validates the complete bounded set, and rejects over-cap state before replaying any pending position/decision writes.
- Added a unit test for capacity boundaries and idempotent re-admission of an existing session key.
- `backtest_retention` is now enforced after insert-once `backtest_runs` persistence. The cleanup query keeps the newest configured number of run metadata documents using deterministic ordering by `created_at_ms` descending and `run_id` ascending.
- Added the matching compound history/retention index and bounded the configured retention value to 1..10,000.
- The Axum–Mongo integration fixture sets retention to two, creates three distinct synthetic run records, and asserts that only two remain.
- Retention deletes only old `backtest_runs` metadata. It never deletes financial/execution records, decisions, positions, or active checkpoints.
- Checkpoints retain their existing TTL safety-net index and explicit session-end cleanup. No collection drop, truncation, or production database operation was performed.

## Growth policy

| Store | Growth control |
|---|---|
| In-memory active sessions | Atomic configurable cap; default 256, hard maximum 10,000 |
| Session checkpoints | TTL index plus explicit session-end cleanup |
| Window history per session | Fixed maximum 12 windows |
| Backtest request | Maximum 64 windows and 1,000 observations per window |
| Backtest run metadata | Configurable count retention; default 100, allowed 1..10,000 |
| Decisions and positions | Preserved as financial/execution records; no automatic deletion |

## Verification

- The new Rust unit test verifies atomic active-session admission boundaries.
- The Axum–Mongo integration workflow verifies count-based `backtest_runs` retention with a disposable database.
- Awaiting current branch CI for Rust formatting, Clippy, workspace tests, and the Mongo integration workflow.
- No production database, broker credential, or real order was used.
