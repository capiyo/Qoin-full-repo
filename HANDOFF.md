# Qoin Android mobile parity handoff

Branch: `work/mobile-parity`  
Repository: `capiyo/Qoin-full-repo`  
Base: `master` at `3df7ad9c754901c807ac81854af33d76a6230a1d`  
Current head before this handoff: `344476ee4ef287f8acca9800ab1932e951a5152b`

## Exact next item

**Wait for and inspect GitHub Actions run `51946256441` (and the preceding `51946249850`) before making another implementation change.** Retrieve all jobs and logs. Fix every TypeScript, static safety test, Expo bundle, Gradle, APK install, activity launch or emulator failure on this branch. Do not mark any check passed based on queued status. The run should exercise the updated `qoin-mobile.yml` workflow, including the static mobile parity tests and hosted emulator at 360dp/320dp.

After the CI/build blocker is resolved, continue with **Backtest parity item BT-10: native diagnostics, paged equity/trade/decision replay, and walk-forward/fee-sweep controls**, using only existing `@qoin/core` API contracts and the web adapter implementations. Add focused tests and update the checklist evidence. Then continue in the user's requested order.

## Current implementation state

Implemented but UNTESTED:
- Scanner actions now call dedicated scanner start/stop APIs; scanner long-press opens backend telemetry.
- Live start/resume are disabled in this mock/demo build; no order path was added.
- Backtest uses provider-backed simulated session APIs with account-purpose selection, cancellation, polling, checkpoint results and instrument-filtered history.
- Removed fake archive sample fallback, sample profile activity, local fake social counts/comments.
- Wallet is read-only; payment mutation APIs are not called.
- Positions use broker-confirmed linked-account positions; synthetic positions were removed from the market feed hook.
- Android package identity corrected to `com.tech.funzy`.
- Added safety regression tests and expanded the feature-by-feature parity audit.
- CI workflow is scoped to push/lockfile writes on this branch; do not allow it to push to `master`.

## Must remain BLOCKED / UNTESTED until contracts or evidence exist

- Likes/comments/replies: no social API contract was found in core API source; do not fabricate local counts or pretend the feature works.
- Extended profile fields/activity/avatar update: backend profile contract not established.
- Backtest diagnostics, paged replay, walk-forward and fee sweep: still not implemented natively.
- Full scanner worker health/coverage details and contextual long-press sheet: only the available scanner snapshot is shown; broader parity is unverified.
- Visual parity: no paired mobile-web/Android screenshots have been captured or compared.
- Emulator runtime: no successful hosted emulator evidence yet; this environment cannot access the user's local Windows emulator.

## Safety and scope

- No merge, pull request, deployment or changes to `master`.
- No real broker orders, live execution starts, deposits or withdrawals.
- Keep desktop and web source unchanged.
- Keep MT5 absent.
- Never weaken existing tests. Code written but not run is UNTESTED.
- Update `frontend/apps/mobile/MOBILE_PARITY_AUDIT.md` and this handoff as evidence changes.
