# Gap decisions and CI failure record

## Step 1 — CI baseline (21 December 2026)

Latest master Actions executions inspected at baseline HEAD `6c2ca1766d93330e401570df75450f0d3e35860a`:

| Run | Workflow | Conclusion | Exact failure evidence |
|---|---|---|---|
| `50878776402` | Verify retired terminal references are absent | success | This workflow is green; it does not make the overall baseline green. |
| `50878776377` | Qoin React Native | failure | Job `Expo SDK 51 generated Android build` ran `grep -q 'gradle-8.6-all.zip' gradle/wrapper/gradle-wrapper.properties` and GitHub Actions reported `##[error]Process completed with exit code 1.` The preceding generated prebuild completed successfully. The separate mobile typecheck and canonical lockfile jobs succeeded. |
| `50878776367` | Qoin live workspace checks | failure | Job `rust-engine`: `error: could not compile `qoin-set-theoretic-attention` (lib test) due to 12 previous errors`; `error: could not compile `qoin-flow-engine` (bin "qoin-flow-engine") due to 376 previous errors`; `error: could not compile `qoin-flow-engine` (bin "qoin-flow-engine" test) due to 252 previous errors`; `##[error]Process completed with exit code 101.` The job also emitted existing dead-code/unused-code diagnostics, including `function `latest_resumable_state` is never used` at `backend/rust-axum/src/adaptive_learning.rs:66` and variants `ReconciliationRejected, CancelRequested, Cancelled, and FailureConfirmed` never constructed at `backend/rust-axum/src/broker_fanout.rs:180`. |
| `50878776376` | Qoin engine checks | failure | Rust engine tests: `test result: FAILED. 648 passed; 13 failed; 6 ignored; 0 measured; 0 filtered out; finished in 1.07s`; `error: test failed, to rerun pass `--bin qoin-flow-engine``; `##[error]Process completed with exit code 101.` |

### Exact failing engine test names and diagnostics

From run `50878776376`, job `rust-engine`:

- `backtest_execution::provider_execution_tests::binance_coinm_shared_simulator_known_fill_fee_and_coin_margin_stop_out`: `invalid execution instrument: invalid instrument: derivative execution requires explicit expiry, strike/right where applicable, and settlement terms; the current execution spec does not represent them`.
- `backtest_execution::provider_execution_tests::binance_usdm_shared_simulator_known_fill_fee_and_stop_out`: same derivative execution-spec validation error.
- `backtest_execution::provider_execution_tests::inverse_contract_notional_is_face_value_divided_by_price_in_settlement_coin`: same derivative execution-spec validation error.
- `backtest_execution::provider_execution_tests::inverse_contract_round_trip_realizes_pnl_in_settlement_currency`: same derivative execution-spec validation error.
- `backtest_execution::provider_execution_tests::long_only_profile_cannot_reverse_position_after_a_partial_entry`: assertion `left: -1`, `right: 0`.
- `backtest_execution::provider_execution_tests::stop_out_liquidation_uses_adverse_tick_rounded_price`: `assertion failed: result.stopped_out`.
- `binance_coinm_contract::tests::inverse_pnl_is_not_linear_quote_currency_pnl`: assertion `left: 0.250000`, `right: 0.025`.
- `broker_catalogue::tests::directory_exposes_multi_market_scope_without_false_readiness`: assertion `left: 22`, `right: 32`.
- `broker_contract::tests::broker_calculated_margin_shortfall_blocks_the_whole_selected_set`: `assertion failed: matches!(result, Err(ContractError::InvalidOrder(_)))`.
- `broker_contract::tests::portfolio_risk_rejects_stale_quotes_and_unsupported_requested_protection`: assertion `validate_portfolio_order(...).is_err()` failed.
- `broker_mock::tests::two_neutral_accounts_on_different_mock_providers_receive_their_own_orders`: `Unsupported("mock opening orders require an attached protective stop")`.
- `execution_lifecycle::tests::late_execution_after_rejection_preserves_terminal_remainder_status`: `called Result::unwrap() on an Err value: InvalidTransition`.
- `forex_routing::tests::unhealthy_or_mismatched_accounts_are_rejected`: `assertion failed: !account_snapshot_eligible(&disabled, "test-fx", "account-1")`.

### Baseline decision

Step 1 is recorded as inspected, not green. The failures above are retained verbatim/with exact test names rather than weakening risk gates, suppressing lints, or changing unrelated behavior to force green. They must be addressed by subsequent implementation only where directly relevant and safe; otherwise the exact residuals remain recorded. No local builds or tests were run. The latest master run conclusion is not represented by a single workflow: the three listed workflows failed and the retired-reference verification succeeded.


## Step 2 — time-constant classification and age-independent recovery

| Constant / path | Classification | Decision and evidence |
|---|---|---|
| Former `DEFAULT_CHECKPOINT_TTL_SECONDS = 24 * 60 * 60` and `QOIN_STATE_PACED_CHECKPOINT_TTL_SECONDS` in `state_paced.rs` | **Storage retention setting** | Removed the TTL configuration and its use as a learner/session eviction rule. `load_active_session_checkpoints` now bounds materialization by `max_active_sessions + 1` without an `expires_at > now` predicate. `handlers/mod.rs` no longer evicts in-memory sessions or deletes persisted checkpoints because their last event is older than the TTL. `SessionCheckpoint` no longer writes an expiry field. Explicit session cleanup remains an explicit operation. Code commits: `b5c40370d5530c94be5e24b9eb95cfdd10006da8`, `7cf81ed1b4892001eb53f5a144deceeb324135c9`. |
| COIN-M `max_feed_gap_ms = 60 * 60 * 1_000` in `providers/binance_coinm/historical_stream.rs` | **Feed setting** | Retained. It determines whether observations within a provider replay window are sufficiently continuous; it is not a learner timeout, edge expiry timer, or checkpoint retention rule. A feed gap may make that window invalid, but does not delete adaptive learner/edge state. |
| Alpaca `ALPACA_CONTEXT_LOOKBACK_MS = 60 * 60 * 1_000` in `providers/alpaca/historical_stream.rs` | **Provider retrieval/context setting** | Retained. It fetches pre-range bar context for indicator initialization and expands the historical source range; it does not control readiness or persistence expiry. |
| Alpaca `config.max_feed_gap_ms = 60 * 60 * 1_000` in `providers/alpaca/historical_stream.rs` | **Feed setting** | Retained as the bar-stream continuity/quality boundary. It does not delete or reset a learner or edge. |
| Five-minute `DEFAULT_WINDOW_MS`, Alpaca `BAR_INTERVAL_MS`, and adaptive `ADAPTIVE_WINDOW_DURATION_MS` | **Processing / observation boundary** | Retained. These define completed causal observation windows and missed-window accounting. Edge expiry is based on observed strength deterioration over later completed windows, not wall-clock age. |
| `STATE_PACED_CHECKPOINT_INTERVAL_MS = 30_000` | **Storage cadence** | Retained as a persistence write cadence only; it does not expire state. |
| Adaptive `label_horizon_ms` / five-minute default | **Causal label-availability boundary** | Retained. It determines when a future outcome can be attached to its originating decision; it does not delete model state. |
| Scanner lease, worker/reconciliation recovery leases, and validated-opportunity/evidence expiry fields | **Liveness / authorization / evidence-validity gates** | Retained. These expire ownership, pending work, validation evidence, or an actionable opportunity—not the underlying adaptive learner or edge history. They must not be repurposed as learner retention. |

### Age-discard audit

- `AdaptiveModelState::can_resume` in `crates/qoin-set-theoretic-attention/src/adaptive.rs` checks state validity and event/availability chronology (`now_ms >= last_available_at_ms`); it imposes no maximum elapsed gap.
- `EdgeLifecycleState::advance` in `edge_lifecycle.rs` discounts confidence across missed completed windows and expires an edge only after observed strength deterioration. No wall-clock expiry timer is used.
- State-paced active-session recovery previously filtered persisted checkpoints by `expires_at`, deleted expired checkpoints on event ingestion, and removed in-memory sessions after a TTL. Those age-based deletion paths are removed by the two Step 2 code commits above.
- The remaining `expires_at_ms` and `lease_expires_at_ms` predicates in handlers belong to bounded validation evidence, opportunity eligibility, and worker ownership/recovery. They are not learner or edge deletion paths.
- No local build, test, lint, format, or typecheck command was run. The proof here is source inspection only; GitHub Actions results after the Step 2 commits are recorded separately in the ledger.
