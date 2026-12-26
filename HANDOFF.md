# Qoin Android mobile parity handoff

Repository: capiyo/Qoin-full-repo  
Branch: work/mobile-parity  
Base: master at 3df7ad9c754901c807ac81854af33d76a6230a1d (master has not moved).  
Current head before this handoff update: a0594f86845370b7ead5d694d0439bb855c1c07f.

## Exact next item

**Inspect the latest Qoin React Native workflow for the current branch head first.** Run 51947685306 was triggered for current code head `a0594f86845370b7ead5d694d0439bb855c1c07f`; its mobile-typecheck, Expo SDK 51 generated Android build, and canonical pnpm lockfile jobs were queued at the last check. Fetch job steps/logs as soon as runners assign them. Fix all TypeScript, safety-test, Expo bundle, Gradle, APK install, activity launch or emulator errors on this branch. Do not infer success from queued status. The hosted emulator step must install and launch the APK at 360dp and 320dp and upload screenshots.

After build/emulator verification, inspect the new TradingView WebView on Android at 320dp/360dp and compare screenshots with mobile web; fix safe-area, touch, scroll and rendering differences. Historical candle volume/grid/source metadata is implemented. Then finish Mechanics variable trace/diagnostics visual comparison, account/profile parity and remaining checklist rows. The persisted-decision → Mechanics snapshot handoff is wired; continuous replay-frame seek remains BLOCKED because the backend has no replay-frame endpoint or stored mechanics_3d frame sequence. Do not synthesize frames. Live chart now uses TradingView WebView; historical chart uses 50,000-event backend history with native OHLC/volume aggregation.

## Implemented since the previous handoff (still UNTESTED)

- Backtest: provider-backed simulated sessions/cancellation, backend polling/checkpoints, instrument-scoped history, owner-scoped run summary, paged equity/trades/decisions, stored diagnostics, walk-forward config/status and in-sample fee sweep/status. Provider request retains the full requested date range; hold-out boundary is passed separately. Actual API response keys points, trades and decisions are consumed.
- Scanner: dedicated scanner-only start/stop APIs. Long-press opens snapshot telemetry, global scanner coverage and per-validated-instrument coverage/provider freshness. No order API is called. Circuit-breaker/rate-limit detail is unavailable in current API response types.
- Brokers: removed hardcoded broker-directory fallback. Only backend catalogue entries are shown, with loading/empty/error states. Broker modal links to Settings for credentials, account discovery and purpose selection.
- Positions: only exact accounts selected for portfolio_reporting are queried.
- Notifications: mark-all-read updates local state only after backend confirmation; errors are surfaced.
- Live/order safety: live-session start and resume remain disabled. Native Mechanics and legacy Dashboard no longer expose a real order ticket. OrderTicket.tsx is inert and has no broker/order/reconciliation API imports. Static regression tests enforce this.
- Archive: removed sample instrument fallback, fake profile activity and fabricated local social counts/comments. Missing social API remains explicit.
- Wallet: read-only; no deposit/withdrawal mutation APIs.
- Android package ID is com.tech.funzy.
- Workflow lockfile commits are scoped to work/mobile-parity; web and desktop source are unchanged.

## Verification state

Latest check suite for current head `a0594f86845370b7ead5d694d0439bb855c1c07f` is run 51947685306. At handoff all three jobs were queued: mobile-typecheck, Expo SDK 51 generated Android build, and Generate and verify canonical pnpm lockfile.

No passing typecheck, test, APK, emulator launch, screenshot or visual-comparison evidence has been confirmed. GitHub returned no job logs because jobs had not started. This repository session cannot access the user's local Windows emulator.

## Remaining known blockers / UNTESTED items

- Archive social likes/comments/replies: no supported backend API contract found.
- Extended profile edit/avatar upload: no supported core API contract established.
- Continuous historical Mechanics frame playback/seek remains blocked: current backend exposes only paged decision/equity/trade records, not persisted replay frames or mechanics_3d sequences. A single stored decision snapshot can open in Mechanics.
- Provider rate-limit/circuit-breaker detail is absent from the scanner health API response currently exposed to core.
- Paired mobile-web/Android screenshots and visual comparison are not yet available.
- Device-auth end-to-end requires configured Firebase/OAuth and email-provider services.
- All checklist items remain UNTESTED until evidence is added. Missing contracts must be marked BLOCKED with exact API absence; never fabricate.

## Safety and scope

- No merge, PR, deployment, or changes to master.
- No real broker orders, deposits, withdrawals or payments.
- Keep desktop and web source unchanged.
- Keep MT5 absent.
- Never weaken tests. Code written but not run is UNTESTED.
- Update frontend/apps/mobile/MOBILE_PARITY_AUDIT.md after each evidence-backed change.

## Mechanics feeder-field parity implementation (source-complete, runtime UNTESTED)

- Ported the desktop feeder scene's Fibonacci geometry, signed measurement deformation, perspective camera defaults/fit, quadratic complete-graph connections, center spokes, three guide planes, depth sorting, node sizing and label placement into a native SVG projection in `MobileMechanicsScreen.tsx`.
- Added desktop-style feeder modal header/copy/legend/edge count and touch drag rotation. Feeder rotation gestures no longer trigger the sheet's swipe-to-dismiss behavior.
- Only the selected engine vector's actual normalized measurement deforms the feeder geometry. Feeder labels do not pretend to be measured values; unknown adaptive variables receive no invented feeder schema.
- No desktop/web files changed. The native renderer uses SVG rather than the desktop WebGL shader pipeline, so lighting/material rendering is an approximation; visual parity is not yet proven.
- Source inspection confirms the expected geometry, camera, complete graph, guide planes, drag controls and modal wiring. Android typecheck/build/emulator checks are still pending; MEC-01/MEC-05 remain UNTESTED. Audit details are in `frontend/apps/mobile/MOBILE_PARITY_AUDIT.md`.
