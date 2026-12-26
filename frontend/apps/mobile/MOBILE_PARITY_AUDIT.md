# Qoin Mobile Parity Audit

Baseline before this implementation: `74eecf4bbeda7eae67d5ff391ddb07ea262c9ea2`; current implementation is on `master`.
Scope: React Native Android compared with the React web application and its shared product workflows.
Rule: desktop/web source is the behavior reference; native screens must use React Native-compatible UI and preserve backend contracts. Desktop files must not be changed for mobile-only parity work.

## 1. Mobile source inventory

### App shell and screens
- `frontend/apps/mobile/App.tsx` — native navigation, auth readiness, root stack, four market tabs.
- `frontend/apps/mobile/src/screens/ArchiveExploreScreen.tsx` — main mobile workspace; archive, market tabs, instrument detail, Mechanics, Backtest mode, quick actions, broker and notification/profile surfaces, scanner and live/paper controls.
- `frontend/apps/mobile/src/screens/DashboardScreen.tsx` — separate market dashboard implementation; currently not mounted by `App.tsx` (the Dashboard route mounts `MainTabs`, which renders `ArchiveExploreScreen`).
- `frontend/apps/mobile/src/screens/LoginScreen.tsx` — native authentication.
- `frontend/apps/mobile/src/screens/SignalScreen.tsx` — standalone manually supplied seven-force research evaluator; not equivalent to live Mechanics.
- `frontend/apps/mobile/src/screens/PositionsScreen.tsx` — positions view.
- `frontend/apps/mobile/src/screens/WalletScreen.tsx` — wallet/funding view.
- `frontend/apps/mobile/src/screens/SettingsScreen.tsx` — settings and broker/account configuration.

### Native reusable components
- `CandleChart.tsx`
- `FeedBanner.tsx`
- `InvestmentPlanPanel.tsx`
- `MarketCoveragePanel.tsx`
- `MobileMechanicsScreen.tsx`
- `MultiHorizonPanel.tsx`
- `OrderTicket.tsx`
- `StatusBadge.tsx`
- `Typography.tsx`

### Web reference surfaces
- `frontend/apps/web/src/components/MechanicsScreen.tsx`
- `frontend/apps/web/src/components/LiveTradingPanel.tsx`
- `frontend/apps/web/src/components/MarketCoveragePanel.tsx`
- `frontend/apps/web/src/components/TradingChart.tsx`
- `frontend/apps/web/src/components/MultiHorizonPanel.tsx`
- `frontend/apps/web/src/components/DerivativesResearchPanel.tsx`
- `frontend/apps/web/src/components/BrokerCredentialConnect.tsx`
- `frontend/apps/web/src/components/BrokerOAuthConnect.tsx`
- `frontend/apps/web/src/backtest/BacktestDiagnosticsPanel.tsx`
- `frontend/apps/web/src/backtest/BacktestWalkForwardControls.tsx`
- provider-specific historical adapters under `frontend/apps/web/src/backtest/providers/`

## 2. Initial parity findings

| Area | Native baseline observed | Parity work required |
|---|---|---|
| App shell | Native stack opens a Dashboard route that mounts ArchiveExploreScreen; a separate DashboardScreen is not mounted. | Reconcile intended homepage composition and navigation without losing the current public Archive entry. |
| Navigation | Bottom bar contains Archive, Forex, Derivatives and Stocks only. Quick actions are separate in ArchiveExploreScreen. | Validate Brokers, Backtest, Live and Scanner actions, active states, navigation consistency and small-screen behavior. |
| Archive | Large native screen includes search, filters, coverage, instrument cards, social actions and details. | Compare each card field/action and data state against web; verify loading/error/empty/pagination behavior. |
| Mechanics | Dedicated native perspective 3D scene and detail sheet; receives decision, market state, stream status and replay inputs. | Verify real 3D output, dynamic variable schema, selection, relationships, live freshness and replay parity on device. |
| Backtest | Instrument detail opens a full-screen modal in Backtest mode. Native panel currently accepts start/end dates, provider/dataset and runs a state-paced backtest. | Web has richer historical-provider/account selection, bounded session controls, walk-forward, fee sweep, cancellation, paged decisions, replay and diagnostics. Bring supported workflows to native parity; do not weaken backend gates. |
| Scanner | Archive screen has scanner state, synchronization, opportunity and toggle state; a separate MarketCoveragePanel exposes global manager/worker coverage. | Compare controls, coverage detail, worker lifecycle, health, errors and refresh behavior with web. |
| Live | Native screen contains a paper-cycle panel and explicit research-only/no-broker-orders disclaimer. | Compare with web LiveTradingPanel: verified live accounts, quote freshness, readiness, risk gates, orders, positions, protection, cancellation, reconciliation and server-owned session lifecycle. Never represent paper mode as live execution. |
| Brokers | Native broker collection and Settings surfaces exist. | Compare supported providers, OAuth/credential forms, linked-account discovery, purpose assignment, readiness and provider status. Do not expose pending adapters as executable. |
| Charts/research | Native CandleChart and MultiHorizonPanel exist. | Compare timeframe selection, indicators, data provenance, interactions and chart/detail sheets. |
| Portfolio | Positions and Wallet screens exist. | Compare account selection, balances, funding/withdrawal state, position operations and reconciliation. |
| Profile/notifications | Archive screen has account/profile and notifications modals with preferences. | Verify all profile actions, unread state, persistence, accessibility and sheet behavior. |
| Comments/social | Archive screen contains per-card likes/comments and a comment target. | Compare backend persistence, counts, thread/reply behavior, empty/error states and mobile composer ergonomics. |
| Visual system | DM Sans and dark Qoin palette are present; some native surfaces use minimal/transparent styling. | Align hierarchy, typography, density, spacing, dividers, touch targets, safe areas, keyboard handling, loading and error states. |

## 3. Parity completion criteria

- Native Android provides the same supported user workflows and backend-backed data as web, with native interaction patterns.
- No fabricated prices, decisions, measurements, broker readiness, backtest results or scanner coverage.
- Missing/stale data is represented explicitly; it is never converted into a measured zero or a successful state.
- Backtests are instrument-scoped and isolated from live order submission.
- Live trading requires the existing server-side authorization, account ownership, risk, idempotency, reconciliation and persistent-session controls.
- Provider adapters marked pending/unavailable remain non-executable.
- Desktop/web source is unchanged by mobile-only implementation commits.
- Each parity area receives focused tests and Android CI/build verification; emulator behavior is checked before claiming completion.

## 4. Implementation order

1. Establish the native app-shell/navigation and homepage parity baseline.
2. Complete Archive/instrument-card parity and shared instrument selection.
3. Complete Mechanics scene/data/replay parity.
4. Complete the instrument-scoped Backtest workflow and native results/diagnostics.
5. Complete Scanner and Market Coverage.
6. Complete Broker linking/account-purpose/readiness parity.
7. Complete native broker order-entry, quote/readiness preflight, order/position management and reconciliation parity while preserving server-side safety controls.
8. Complete charts, portfolio, wallet, profile, notifications and social interactions.
9. Run mobile typecheck, tests, Android build, install and emulator regression checks.

This audit is a source-code baseline, not a claim that any workflow has passed runtime verification.


---

# 5. Exhaustive web-to-native parity checklist

Status vocabulary: **DONE** requires implementation plus recorded runtime evidence; **BLOCKED** requires the exact missing contract/dependency; **UNTESTED** means code exists but has not passed the required device checks. A source-code match alone is not DONE. All entries below start UNTESTED until evidence is attached.

## 5.1 App shell, header, navigation and responsive layout

| ID | Web behavior / native acceptance check | Native implementation / source | Status |
|---|---|---|---|
| SHELL-01 | Initial public Archive/home opens without authentication | `App.tsx`, `ArchiveExploreScreen` | UNTESTED |
| SHELL-02 | Qoin wordmark, notification entry, profile/avatar entry | `ArchiveExploreScreen` header | UNTESTED |
| SHELL-03 | Header collapses/returns consistently with scroll direction; no overlay dead-space | header visibility callback + `TabBar` | UNTESTED |
| SHELL-04 | Safe-area top/bottom insets, Android status/navigation bars, keyboard resize | `SafeAreaProvider`, `SafeAreaView` | UNTESTED |
| SHELL-05 | 36dp title hierarchy; 32dp compact action targets; tab/list top padding equals measured header height | Native styles | UNTESTED |
| SHELL-06 | 320dp width: no clipped header, tabs, modal actions or horizontal overflow | Native screens | UNTESTED |
| SHELL-07 | 360dp width: same controls and content order as mobile web | Native screens | UNTESTED |
| SHELL-08 | Archive / Forex / Derivatives / Stocks tabs preserve selected state and route content | `App.tsx` `TabBar` | UNTESTED |
| SHELL-09 | Brokers / Backtest / Live / Scanner quick actions open the matching surface and expose active state | `ArchiveExploreScreen` | UNTESTED |
| SHELL-10 | Back gesture, Android system back, modal dismissal and nested navigation preserve prior selection | Native stack + modal state | UNTESTED |

## 5.2 Authentication, profile and notifications

Web references: application auth/session shell and profile/notification controls. Native references: `LoginScreen.tsx`, `App.tsx`, `ArchiveExploreScreen.tsx`.

| ID | Control / state / API contract | Acceptance check | Status |
|---|---|---|---|
| AUTH-01 | Email entry → request verification code | Loading, validation, provider error, resend cooldown/error are visible | UNTESTED |
| AUTH-02 | Six-digit code entry → verify code | Invalid/expired code and successful session states | UNTESTED |
| AUTH-03 | Change email / resend code | Controls restore the correct prior state | UNTESTED |
| AUTH-04 | Google ID-token sign-in | OAuth cancel, missing token, provider error and success | UNTESTED |
| AUTH-05 | Auth subscription / account switch | Private cache is cleared and public Dashboard reset is deterministic | UNTESTED |
| AUTH-06 | Logout from profile menu | Confirm/sign-out, protected route reset, auth cache cleared | UNTESTED |
| AUTH-07 | Profile menu actions | Wallet, Settings, Positions and Login destinations are reachable | UNTESTED |
| PROF-01 | Authenticated profile identity | Display current Qoin/Firebase identity without fabricated profile fields | UNTESTED |
| PROF-02 | Edit profile fields / upload avatar | Persist display name and avatar to backend | BLOCKED — no profile update/avatar upload API function or route contract exists in the current core/backend source. |
| NOTIF-01 | Open notifications sheet and mark unread items read | Unread count and read state refresh from backend | UNTESTED |
| NOTIF-02 | Notification preferences toggles | Persist, reload and show save/error state | UNTESTED |
| NOTIF-03 | Empty, loading, stale and failed notification requests | No fabricated notifications or zero-count success | UNTESTED |

Native auth API calls: `requestQoinEmailCode`, `verifyQoinEmailCode`, `signInWithGoogleIdToken`, `subscribeQoinAuth`, `signOutQoinUser`. Notification calls: `getQoinNotifications`, `getQoinNotificationPreferences`, `updateQoinNotificationPreferences`, `recordQoinNotification`, `markQoinNotificationsRead`.

## 5.3 Archive, instrument cards and social interactions

Web reference: Archive/home instrument feed and shared Qoin API contracts. Native source: `ArchiveExploreScreen.tsx`.

| ID | Control / gesture / state | Acceptance check | Status |
|---|---|---|---|
| ARC-01 | Archive feed initial load / pull-to-refresh | Real provider-backed items only; loading/error/retry/empty states | UNTESTED |
| ARC-02 | Archive / Forex / Stocks / Derivatives filtering | Filter changes dataset and preserves tab selection | UNTESTED |
| ARC-03 | Search field, clear action, keyboard submit | Case-insensitive symbol/name search; empty result state | UNTESTED |
| ARC-04 | Instrument card tap | Opens selected instrument detail and retains identity/venue/provider | UNTESTED |
| ARC-05 | Card metadata, quote, change, provider and freshness labels | Missing/stale values render unavailable, never sample prices | UNTESTED |
| ARC-06 | Like/unlike action | Backend mutation, optimistic rollback on failure, count consistency | BLOCKED — no like/unlike API function or route contract exists in the current core/backend source. |
| ARC-07 | Comment count / open comments sheet | Existing thread, author/time, loading and empty states | BLOCKED — no comment/thread read API or backend route exists in the current source tree. |
| ARC-08 | Comment composer / submit | Auth gate, validation, pending state, backend error and persisted reply | BLOCKED — no comment/reply write API or backend route exists in the current source tree. |
| ARC-09 | Card share action | Native share sheet receives canonical instrument/link data | UNTESTED |
| ARC-10 | Card overflow / long-press actions | Every action has a real handler; unsupported web actions recorded BLOCKED | UNTESTED |
| ARC-11 | Pagination / infinite scroll | Cursor continuity, duplicate suppression and terminal-page state | UNTESTED |
| ARC-12 | Instrument detail close/back | Return to exact scroll position and filter/search state | UNTESTED |

Relevant native data calls: `getQoinInstruments`, `getQoinStocksInstruments`, `getQoinNews`, `getQoinCalendar`, `getQoinMarketState`, `getQoinAlgorithmCatalogue`, `getQoinBrokerCatalogue`, `getQoinAlgorithmSelections`, `saveQoinAlgorithmSelection`, `getQoinInvestmentPlan`, `saveQoinInvestmentPlan`, `subscribeQoinStream`. No social/comment/thread/reply API functions or backend routes exist in the current source tree; ARC-06 to ARC-08 are BLOCKED. No client-side/local-only like or comment count qualifies.


Social/profile API blockers were checked against the current @qoin/core API source and repository file tree: no social/comment/thread/reply routes or profile/avatar update routes were found. Do not replace these BLOCKED items with local storage or fabricated counters.

## 5.4 Brokers, credential connection and linked account discovery

Web references: `BrokerCredentialConnect.tsx`, `BrokerOAuthConnect.tsx`, web account settings and provider readiness controls. Native source: `SettingsScreen.tsx`, broker modal in `ArchiveExploreScreen.tsx`.

| ID | Control / state | Acceptance check | Status |
|---|---|---|---|
| BRK-01 | Broker directory and provider capability/status | Only providers and capabilities returned by backend are actionable | UNTESTED |
| BRK-02 | Connect via provider-specific credential form | Required fields, secure entry, submit, pending/error/success | UNTESTED |
| BRK-03 | OAuth connect / callback / cancellation | Correct provider state, callback validation and error recovery | UNTESTED |
| BRK-04 | Credential connection status / disconnect | Backend state refresh and safe disconnect behavior | UNTESTED |
| BRK-05 | Discover linked subaccounts | Loading, partial results, provider error and empty state | UNTESTED |
| BRK-06 | Verify account and market-data access | Verification timestamp and health must be provider-backed | UNTESTED |
| BRK-07 | Select exact account for each purpose | Market data, backtest data, live trading, funding, withdrawal, portfolio reporting remain distinct | UNTESTED |
| BRK-08 | Purpose selection persistence | Reload verifies persisted selection; no implicit live opt-in | UNTESTED |
| BRK-09 | Broker readiness and unsupported adapters | Pending adapters remain disabled; never show as connected/executable | UNTESTED |

Native API calls: `getQoinBrokerAccounts`, `getQoinBrokerAccountPurposeSelections`, `getQoinProviderCredentialCatalogue`, `getQoinBrokerCredentialConnections`, `connectQoinBrokerAccountNative`, `disconnectQoinBrokerAccount`, `putQoinBrokerAccountPurposeSelection`, `discoverQoinBrokerAccounts`, `verifyQoinBrokerAccount`, `getQoinBrokerSelections`, `saveQoinBrokerSelections`, `getQoinBrokerReadiness`, `getQoinBrokerCatalogue`.

## 5.5 Scanner and market coverage (research only)

Web reference: `MarketCoveragePanel.tsx`, scanner status/coverage controls. Native sources: `ArchiveExploreScreen.tsx`, `components/MarketCoveragePanel.tsx`.

| ID | Control / state / gesture | Acceptance check | Status |
|---|---|---|---|
| SCN-01 | Scanner start tap | Auth gate, request state, backend acknowledgement and status refresh | UNTESTED |
| SCN-02 | Scanner stop tap | Stop command, pending state and confirmed stopped state | UNTESTED |
| SCN-03 | Scanner status panel | Server status, heartbeat, stale/error state and last update | UNTESTED |
| SCN-04 | Coverage summary | Actual provider/instrument/market counts with provenance | UNTESTED |
| SCN-05 | Worker/child scanner coverage | Active, queued, leased, failed and recovered workers shown from API | UNTESTED |
| SCN-06 | Provider health/freshness details | Per-instrument freshness, provider configuration and worker lease state | UNTESTED |
| SCN-07 | Long-press scanner card | Opens contextual worker/provider details sheet; no accidental start | UNTESTED |
| SCN-08 | Refresh / retry / empty coverage | Missing data is explicit; no synthetic zero coverage | UNTESTED |
| SCN-09 | Scanner isolation | Scanner can observe/produce research signals only; no order submission path | UNTESTED |
| SCN-10 | Provider rate-limit / circuit-breaker telemetry | Per-provider rate-limit and circuit state | BLOCKED — `QoinMarketProviderHealth` exposes freshness/configuration/worker lease only; no rate-limit or circuit-breaker fields/API route are available. |

Native scanner quick action calls only `startQoinScanner` / `stopQoinScanner`; long-press opens the backend snapshot, the existing `MarketCoveragePanel` (global catalogue/worker coverage), and per-validated-instrument `getQoinMarketDataCoverage` / `getQoinMarketProviderHealth` diagnostics. The backend snapshot does not expose every provider circuit-breaker/rate-limit field; those remain BLOCKED unless a supported API is added. Scanner-to-order isolation is covered by a static safety test but remains UNTESTED until CI passes.

## 5.6 Backtest (simulated only)

Web references: `BacktestDiagnosticsPanel.tsx`, `BacktestWalkForwardControls.tsx`, web historical-provider selectors and persisted session/history controls. Native source: `MobileBacktestPanel` in `ArchiveExploreScreen.tsx`.

| ID | Control / state / gesture | Acceptance check | Status |
|---|---|---|---|
| BT-01 | Instrument-card Backtest entry | Opens instrument-scoped modal with exact symbol/provider/venue | UNTESTED |
| BT-02 | Start / end date and provider/dataset selection | Valid bounded range and provider availability checks | UNTESTED |
| BT-03 | Start button | Sends only selected instrument and bounded historical range | UNTESTED |
| BT-04 | Stop/cancel | Cancels only the selected backtest job and confirms terminal state | UNTESTED |
| BT-05 | Long-press backtest entry | Opens run configuration/history modal without starting a run | UNTESTED |
| BT-06 | Session history / reopen prior run | Backend-persisted sessions, pagination and access control | UNTESTED |
| BT-07 | Progress | Server job state, processed/total events and recoverable polling | UNTESTED |
| BT-08 | Results and aggregate metrics | Real backend result; no local state-paced imitation | UNTESTED |
| BT-09 | Decision replay | Paged decisions, selected decision, replay frame and Mechanics handoff | UNTESTED |
| BT-10 | Diagnostics | Costs, fees, slippage, data provenance, gates and warnings | UNTESTED |
| BT-11 | Walk-forward configuration/results | Train/evaluate/step/holdout/folds/carry-state persisted and rendered | UNTESTED |
| BT-12 | Fee sensitivity sweep | In-sample-only sweep; holdout isolation remains intact | UNTESTED |
| BT-13 | Empty/error/partial results | Missing provider/data or failed job is explicit | UNTESTED |
| BT-14 | Live/backtest isolation | Tests and backtests cannot submit real or paper broker orders | UNTESTED |

Native now calls the existing provider-backed session APIs (`startQoinBacktestSession`, `getQoinBacktestSession`, `cancelQoinBacktestSession`) rather than the retired generic replay route. The panel additionally calls owner-scoped persisted run summary, equity, trade and decision pagination APIs, plus the existing walk-forward and fee-sweep APIs. The backend response keys are `points`, `trades` and `decisions` (not a generic `items` array). Implementation exists but remains UNTESTED until typecheck, tests, APK and emulator evidence pass.

## 5.7 Live session (server-owned lifecycle; native order-entry parity remains incomplete)

Web reference: `LiveTradingPanel.tsx` plus broker order/position, quote, readiness, kill-switch and reconciliation controls. Native source: paper/session controls in `ArchiveExploreScreen.tsx`, settings session controls.

| ID | Control / state / gesture | Acceptance check | Status |
|---|---|---|---|
| LIVE-01 | Live entry | Requires authenticated user and explicitly selected verified live broker account | UNTESTED |
| LIVE-02 | Broker requirement | No brokerless live state and no default provider | UNTESTED |
| LIVE-03 | 1.5-second long-press arm | Press duration, cancellation and visual armed countdown verified | UNTESTED |
| LIVE-04 | Tap stop | Server stop request and confirmed stopped state | UNTESTED |
| LIVE-05 | Server-side session status | Session survives app process death but does not auto-resume on client launch | UNTESTED |
| LIVE-06 | Risk/readiness/quote gates | All backend gates fail closed; stale quote and kill-switch states visible | UNTESTED |
| LIVE-07 | Native broker order/position actions | BLOCKED — native Mechanics order ticket is still a placeholder; port the web quote/readiness, order, protection, cancellation and reconciliation flow before enabling mobile order submission | BLOCKED |
| LIVE-08 | Reconciliation and history | Mock/demo fixtures only; real provider receipts never fabricated | UNTESTED |
| LIVE-09 | Session ownership | Another user's session/account is never exposed | UNTESTED |

Web source API surface includes `getQoinBrokerAccounts`, `getQoinBrokerReadiness`, `getQoinAlgorithmDecision`, `getQoinBrokerQuote`, `getQoinForexRoutePreview`, `submitQoinOrder`, `reconcileQoinOrder`, `getQoinOrderHistory`, `getQoinBrokerPositions`, `closeQoinBrokerPosition`, `modifyQoinBrokerPositionProtection`, `getQoinPositionOperation`, `cancelQoinBrokerOrder`, `modifyQoinBrokerOrder`, `getQoinOrderOperation`, `getQoinKillSwitch`, `engageQoinKillSwitch`, `releaseQoinKillSwitch`, `getQoinGlobalKillSwitch`, `engageQoinGlobalKillSwitch`, `releaseQoinGlobalKillSwitch`. These are recorded for parity mapping only; real order/payment actions are prohibited in this task.

## 5.8 Mechanics, chart and replay

Web references: `MechanicsScreen.tsx`, `TradingChart.tsx`, `MultiHorizonPanel.tsx`. Native: `MobileMechanicsScreen.tsx`, `CandleChart.tsx`, `MultiHorizonPanel.tsx`.

| ID | Control / state / gesture | Acceptance check | Status |
|---|---|---|---|
| MEC-01 | Native 3D scene | Scene renders at 320/360dp without clipped nodes or SVG/runtime crash | UNTESTED |
| MEC-02 | Decision-bound variable schema | Variables and feeders derive from actual engine payload, not fixed seven-item demo schema | UNTESTED |
| MEC-03 | Variable/node selection | Tap selects and displays exact source/value/provenance | UNTESTED |
| MEC-04 | Relationship/edge selection | Selected relationship and weights match web engine data | UNTESTED |
| MEC-05 | Rotation/gesture controls | Touch gesture and accessibility controls do not block scrolling | UNTESTED |
| MEC-06 | Replay timeline | Replay frames, current index, pause/play and seek match persisted replay | UNTESTED |
| MEC-07 | Historical/backtest Mechanics | Correct mode and decision identity are retained | UNTESTED |
| MEC-08 | Empty decision / demo instrument | Honest empty state; no invented vector or measured zero | UNTESTED |
| MEC-09 | Trace/diagnostics | Feature trace, gate diagnostics, strategy snapshot and raw inputs are inspectable | UNTESTED |
| MEC-10 | Chart timeframe/interaction | Native chart preserves supported web timeframe, crosshair/selection and data freshness | UNTESTED |
| MEC-11 | Multi-horizon panel | All supported horizons and loading/error/empty states | UNTESTED |

Native engine calls include `getQoinAlgorithmDecision`, `getInstrumentVector`, `getQoinAlgorithmSelections`, `saveQoinAlgorithmSelection`, `getQoinMarketState`, `subscribeQoinStream`. Web Mechanics additionally reads `getQoinBacktestSessions`, `getQoinDecisionExecutionAttempts`, `getQoinAdaptiveTemporalHistory`. Native parity for these historical/replay evidence surfaces is not yet demonstrated.

## 5.9 Wallet, positions and settings

Web reference: account, portfolio and wallet workflows. Native: `WalletScreen.tsx`, `PositionsScreen.tsx`, `SettingsScreen.tsx`.

| ID | Control / state | Acceptance check | Status |
|---|---|---|---|
| ACCT-01 | Wallet balance/history refresh | Signed-in loading, empty, error and current balance state | UNTESTED |
| ACCT-02 | Deposit/withdraw form | Native wallet currently displays backend balance/history only; connect provider-backed STK Push/B2C flows and callback reconciliation before enabling payment controls | BLOCKED |
| ACCT-03 | Payment idempotency/history | No real payment request; only deterministic mock contract tests | UNTESTED |
| ACCT-04 | Positions account selection/list | Backend-backed positions; explicit loading/empty/error | UNTESTED |
| ACCT-05 | Position details/close/protection | Mock/demo only; no live close/modify requests | UNTESTED |
| ACCT-06 | Trading preferences | Load/save and server validation errors | UNTESTED |
| ACCT-07 | Broker credential fields | Secure text entry, validation and no secret logging | UNTESTED |
| ACCT-08 | Session settings | Authenticated backend start/resume/pause/stop/emergency-stop lifecycle; start requires explicitly selected verified live accounts and instruments | UNTESTED |

Native wallet source is read-only and does not import or invoke deposit/withdraw mutations. It uses explicit refresh with loading/error/empty states; verify these states and pull-to-refresh on device.

## 5.10 Cross-screen evidence matrix

| Screen / width | Typecheck | Focused tests | APK build | Emulator run | Screenshot vs mobile web |
|---|---|---|---|---|---|
| Shell/header at 320dp | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED |
| Shell/header at 360dp | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED |
| Auth/profile/notifications | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED |
| Archive/social | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED |
| Brokers/account discovery | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED |
| Scanner/coverage | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED |
| Backtest/history/diagnostics | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED |
| Live session safety surface | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED |
| Mechanics/chart/replay | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED |
| Wallet/positions/settings | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED |

## 5.11 Known blockers and scope decisions

- **Emulator access:** this repository session can update GitHub source and trigger hosted CI, but it has no access to the user's local Windows emulator/device. A hosted emulator workflow is required for reproducible device evidence; local device screenshots cannot be claimed from source-only work.
- **Web screenshot comparator:** a reproducible mobile-web browser capture and paired Android capture must be added before visual parity can be marked DONE.
- **API contract gaps:** any web action with no existing backend/core API must remain UNTESTED or BLOCKED with the exact absent route/type recorded after inspecting the OpenAPI and `@qoin/core` implementation. No endpoint may be invented.
- **No financial execution:** no real orders, broker writes, funding, withdrawals or payments may be executed in this branch. UI actions must be visibly demo-only or disabled.
- **Device-dependent auth:** Google OAuth and email delivery require configured Firebase/OAuth and email-provider credentials; CI must not print credentials. Tests may use deterministic auth mocks only.
- **Baseline commit:** branch was created from `master` at `3df7ad9c754901c807ac81854af33d76a6230a1d`. The prior audit/auth/navigation work was inherited and is not reimplemented here.



### BT-10 to BT-12 implementation note (UNTESTED)

The native panel now:
- Reads `/api/v1/backtest/runs/{run_id}/summary` and renders stored execution diagnostics from `aggregate_metrics.diagnostics`.
- Loads owner-scoped paged equity, trades and decisions from the existing core API functions. It consumes the backend's actual response keys (`points`, `trades`, `decisions`) and cursor fields.
- Provides explicit load-more controls for each replay stream.
- Adds chronological train/evaluate/step/holdout/fold/carry-state controls and starts/polls the existing walk-forward job API.
- Adds in-sample fee sensitivity values and starts/polls the existing parameter-sweep API, retaining the separate hold-out start boundary.
- Does not add a new backend route or claim live-promotion authorization.

Code/test commits: `4c468723`, `94c9c41a`, `cb6dabfb`. Static tests were extended for the existing replay and analysis API wiring. All BT items remain UNTESTED pending actual CI and device evidence; Mechanics handoff from a selected replay decision and richer chart/diagnostic visual parity remain open.


### Scanner implementation note (UNTESTED)

Dedicated scanner start/stop endpoints are wired. A 500ms long-press opens scanner telemetry, the already-implemented global coverage panel (manager/child counts, queue, fresh coverage, stale/failure/lease totals), and per-validated-opportunity coverage/provider freshness details. Provider rate-limit/circuit-breaker specifics are not present in the returned core types and are not fabricated. No scanner order controls were added. See commits `09052b09` and `7e2ef9f0`.

### Account and notification implementation note (UNTESTED)

- Positions now query only exact broker accounts explicitly assigned to the `portfolio_reporting` purpose; linked accounts are not silently aggregated into the portfolio view. If no purpose selection exists, the screen reports no selected accounts rather than reading all active accounts. Commit `cdb49ba4`.
- Mark-all-read now waits for the owner-scoped backend mutation to succeed before changing local notification state and displays a failure alert instead of silently claiming success. Commit `7d1e9b01`.
- Extended profile/avatar editing still has no established core API contract; the UI remains limited to authenticated identity and account controls. No synthetic profile details are supplied.

### Broker modal and positions implementation note (UNTESTED)

- The broker quick modal now renders only the backend broker catalogue; the hardcoded provider fallback list was removed. Catalogue loading/empty/error states are explicit, and a direct action opens Settings for credential entry, linked-account discovery and purpose-specific account selection. Static regression coverage added. Commit `868417b5`, test `0a25894d`, account settings route link `ef3d0d79`.
- Positions are now restricted to exact accounts selected for `portfolio_reporting`, not every active linked account. Commit `cdb49ba4`.

### Live/order isolation implementation note (UNTESTED)

Mobile Settings now calls the existing owner-authenticated backend session creation endpoint and exposes resume for paused sessions. Start requires selected instruments plus explicit `live_trading` account-purpose selections; each selected account must be live, active, trading-enabled, provider-verified and healthy. The backend remains authoritative for funding, capability, risk, protective-order, idempotency, reconciliation and release gates. The phone does not own the session lifecycle. Native `OrderTicket.tsx` remains an inert placeholder and the native Mechanics order path is not yet ported; do not claim mobile broker order-entry parity. Wallet remains read-only until native M-Pesa provider flows and callback reconciliation are wired. All changes remain UNTESTED until CI and device evidence pass.


### Mechanics 3D feeder-field parity implementation (source-complete, runtime UNTESTED)

The mobile Mechanics variable-selection surface now follows the desktop feeder-field composition and geometry in `MobileMechanicsScreen.tsx`:

- The native modal uses the desktop `FEEDER GEOMETRY · SPACING 3` header, selected-variable title/description, center/feeder legend, and complete-graph edge count.
- Feeder node positions use the same six-point Fibonacci-sphere construction (radius 2.18, phase 0.7) and the same signed live-measurement deformation terms as desktop. The main center remains at the origin.
- The mobile projection ports the desktop perspective camera (45-degree-class field of view, yaw/pitch defaults, portrait camera-distance fit, and depth sorting). The three orthogonal guide planes, quadratic curved peer links, center spokes, node scale, labels and depth treatment are rendered with native SVG so the screen does not depend on browser WebGL.
- Drag gestures rotate the field with desktop-equivalent yaw/pitch sensitivity. The feeder sheet no longer interprets a rotation drag as a swipe-to-dismiss. Close/backdrop dismissal remains available.
- The field receives the selected live/replay Mechanics vector. Only its actual normalized engine measurement deforms the geometry; feeder inputs remain labels/structure, not invented measurements. Unknown adaptive variables still do not receive fabricated feeder definitions.
- Desktop/web source was not modified.

**Important limitation:** this is a native SVG perspective renderer, not the desktop WebGL shader pipeline. Camera, scene geometry, connections, depth ordering, labels and interactions are aligned, but GPU lighting/material rendering is an approximation. MEC-01 and MEC-05 remain UNTESTED until Android typecheck/build and 320dp/360dp emulator visual checks pass; do not mark visual parity DONE from source inspection alone.

### Backtest decision-to-Mechanics handoff (UNTESTED / replay-frame stream BLOCKED)

Persisted decisions now expose an Open Mechanics action. It fetches the exact owner-scoped decision detail with getQoinBacktestDecision, passes stored vector/adaptive/market-mechanics trace fields into the native 3D Mechanics screen, and labels the view as a stored decision snapshot when no replay frames are present. The backend replay API exposes paged decisions, equity points and trades, but no replay-frame endpoint or persisted mechanics_3d frame sequence; therefore timeline seek/continuous historical frame playback remains BLOCKED by the absent API data contract. No coordinates or intermediate frames are synthesized. Static handoff test added. Commits `ffd04d63`, `7e74b529`, `d1f2250c`, test `e6063672`.

### Native chart implementation note (UNTESTED)

Live Mechanics charts now use a native React Native WebView loading the same TradingView widget URL/configuration as the web TradingChart, with the exact instrument market/symbol mapping and explicit load/error states. Historical/backtest Mechanics continues to use owner-backed Qoin historical candles (up to 50,000 events, aggregated for native rendering), now with OHLC candles, volume histogram, price grid and source/time-range metadata. The WebView dependency is pinned to 13.8.6 for the Expo SDK 51 branch. No typecheck, APK, device, or screenshot comparison has passed yet. Commits `a9759501`, `2b0150e3`, `48752660`, `7e50eb14`, `a44c8f84`; regression test `9059c8b4`.
