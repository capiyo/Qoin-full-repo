# Mobile parity implementation progress

Latest implementation commit: `bc1aff5e2a8c68f1be4e41da0f480293d4ce5be3`

## Completed in this pass

- Added a root navigation reference so authentication state transitions can reset the stack to the public Dashboard after successful sign-in or sign-out. This covers both email verification and Google sign-in because both feed the shared Qoin auth subscription.
- Changed the native Login route to a bottom modal presentation.
- Registered native Settings and Positions routes.
- Added authenticated account-menu entries for Positions and Broker & trading settings.
- Kept Wallet route and its existing authenticated M-Pesa flow.
- Kept the public Dashboard as the initial route; authentication is not required to browse public research.
- Preserved the existing email one-time-code and Google ID-token sign-in integrations. No password-based flow was invented because the native client currently uses the backend email-code contract.

## Verification

GitHub Actions were created for commit `bc1aff5e2a8c68f1be4e41da0f480293d4ce5be3`. At the time of this update, mobile typecheck and Expo Android build checks were queued, not passed. No emulator verification has been performed from this environment.

## Still required before parity can be called complete

- Full feature-by-feature behavior comparison and implementation for Mechanics, Backtest, Scanner, Live, Broker account discovery/credentials/purpose assignment, chart/replay, archive/social, portfolio and wallet.
- Login end-to-end verification against configured Firebase and the production email-code service, including account creation, existing-account login, expired/invalid code, resend, cancellation, sign-out and account switching.
- Native route and modal tests, mobile typecheck, Android release build, install and real emulator regression.
- Confirm all live-trading controls use server-owned persistent sessions and existing authorization, account ownership, risk, idempotency and reconciliation gates.
- Keep desktop and web unchanged during native-only work.

Do not interpret this progress note as a completion certificate.


---

## Branch work/mobile-parity implementation update

Branch base: `master` at `3df7ad9c754901c807ac81854af33d76a6230a1d`.
Current branch head at this note: `344476ee4ef287f8acca9800ab1932e951a5152b`.

### Code changes made (all remain UNTESTED until CI/device evidence)

- Replaced scanner start/stop calls that incorrectly invoked trading-session APIs with the dedicated `startQoinScanner` / `stopQoinScanner` endpoints. Added a scanner telemetry sheet opened by long-press.
- Disabled live-session start and resume in the mock/demo parity build. Existing stop/emergency-stop controls remain available for an already-running server session.
- Replaced the retired generic backtest endpoint (which always rejects) with provider-backed, simulated backtest sessions. The native panel now loads supported historical providers, respects the separate `backtest_data` account-purpose selection, starts/cancels sessions, polls backend status, shows checkpoints/results, and lists persisted sessions for the selected instrument.
- Removed the sample archive fallback, sample profile/activity content, and local-only fabricated social likes/comments. Archive now shows only validated backend opportunities; comments explicitly report the absent backend social contract rather than inventing counts.
- Wallet is read-only in this branch: deposit and withdrawal mutations are removed. Positions now load broker-confirmed positions from linked account APIs; synthetic `mockPositions` usage was removed from the native feed hook.
- Aligned Android package ID to `com.tech.funzy`, matching the Firebase app identity.
- Added static safety regression tests for scanner/order isolation, payment mutation absence, real positions, absence of sample/social fixtures, provider-backed backtest sessions and Android package identity.
- Expanded `MOBILE_PARITY_AUDIT.md` into screen-by-screen controls/API/state/evidence checklists. Every item remains UNTESTED until device and screenshot evidence exists.
- Scoped mobile workflow push/lockfile writes to `work/mobile-parity`, never `master`; added hosted emulator install/launch/screenshot steps at 360dp and 320dp.

### Verification state

GitHub Actions runs `51946189487`, `51946249850`, and `51946256441` were observed queued. No typecheck, test, APK, hosted-emulator, screenshot, or visual-comparison result has been confirmed. No local emulator is accessible from this repository session. Code-only changes are not DONE.

### Known API blockers

- Archive likes/comments/threads/replies: no corresponding like/comment/social API functions or route contracts were found in `frontend/packages/core/src/qoinApi.ts`. Native controls are disabled or show the missing-contract state.
- Extended profile fields/activity/avatar upload: no account-profile read/update contract was established during this pass; the fabricated profile sample was removed.
- Full native backtest parity still lacks walk-forward/fee-sweep controls, diagnostics, full paged decision/equity/trade replay and chart-to-replay navigation.
- Full scanner coverage/health/worker lifecycle detail and long-press contextual detail beyond the available scanner snapshot remain unverified.
- Login, OAuth and account workflows require configured provider services for end-to-end device verification.

Do not mark any feature DONE until the checklist evidence matrix is updated with passing typecheck/tests, successful APK install/launch, 320dp and 360dp screenshots, and mobile-web comparison. Do not execute real orders or payments.


## 2026-12-26 continued branch work (UNTESTED)

Current branch head at this update: 2b02a1367cf0153aa39360f1d42c29ebddd00605 (HANDOFF refresh). Master remains at 3df7ad9c754901c807ac81854af33d76a6230a1d.

Additional implementation: native persisted backtest summary/paged replay/walk-forward/fee sweep; scanner global and per-instrument coverage/health; broker catalogue fallback removal and Settings link; portfolio_reporting account scoping; backend-confirmed notification read state; inert native order ticket across Mechanics and legacy Dashboard; duplicate disabled prop and unused import cleanup. Static safety tests extended. No successful CI or emulator evidence; latest run 51947385305 remains queued. See root HANDOFF.md for exact next item. Do not mark any checklist item DONE.
