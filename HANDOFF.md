# Qoin Android mobile parity handoff

Repository: capiyo/Qoin-full-repo  
Authoritative branch: `master` (the only branch for active product work).  
Baseline before this update: `74eecf4bbeda7eae67d5ff391ddb07ea262c9ea2`.

## Current work

This handoff is maintained on authoritative `master`. The former `work/mobile-parity` branch is historical implementation context only, not the active branch. Do not create feature/integration branches or PRs for this repository.

## Live trading lifecycle

- Mobile Settings exposes authenticated backend live-session start and resume controls.
- Starting requires explicitly selected instruments and explicitly selected live-trading accounts that are active, provider-verified, healthy and trading-enabled.
- The session is server-owned and persists independently of the phone/app connection.
- Pause, resume, stop and emergency-stop commands remain owner-authenticated backend operations.
- Backend execution must fail closed for missing funding confirmation, provider capability, risk checks, protective orders, idempotency, reconciliation, kill-switch and release authorization.
- This does not certify mobile broker order-entry parity. Native Mechanics order entry remains a research-only placeholder. Mobile order submission, quote/readiness preflight and order/position reconciliation must be ported from the web LiveTradingPanel before claiming complete mobile live-trading parity.
- A session request being accepted is not evidence that any order is authorized or dispatched. Do not weaken deployment safeguards.

## Wallet

Wallet remains read-only on mobile and displays authenticated backend balance and transaction history. M-Pesa STK Push deposits and Daraja B2C withdrawals must not be represented as available until the native UI is connected to provider-backed endpoints and callback/reconciliation states are verified. No fabricated payment confirmations.

## Verification state

- Run mobile typecheck, node safety tests, Expo Android bundle, generated native Android build, emulator install/launch and screenshots.
- All parity rows remain UNTESTED until evidence exists for the exact commit.
- The mobile workflow runs on pushes to master; this trigger change is not a passing-build claim.
- Do not infer successful builds from source inspection or queued CI.

## Existing mobile parity constraints

- Mechanics uses a native SVG perspective renderer; it approximates desktop WebGL rendering and needs device visual comparison.
- Continuous historical Mechanics frame playback remains blocked until a persisted frame-stream API exists. Do not synthesize frames.
- Scanner controls remain scanner-only; no order submission path is permitted from Scanner.
- Provider rate-limit/circuit-breaker telemetry remains unavailable in the current mobile health contract.
- Profile/avatar update and social like/comment/reply APIs remain blocked where backend contracts are absent.
- Desktop and web must remain unchanged for mobile-only work.
- Qoin branding remains canonical; Android/Firebase identity remains `com.tech.funzy`.
- MT5 remains completely absent.

## Safety and scope

- No real broker orders, M-Pesa deposits or withdrawals in tests or CI.
- No deployment or release authorization is implied by this commit.
- Never bypass owner/account checks, broker capability checks, funding confirmation, risk limits, protective-order requirements, idempotency, reconciliation or kill switches.
- Code written but not run is UNTESTED. Record exact CI run IDs and passing job evidence when available.
