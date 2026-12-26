# Qoin Mobile Parity Audit

Baseline: `master` at `d4a04d079f568a114c7e746e22a73fb46728cde7`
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
7. Complete Live trading surfaces while preserving server-side safety controls.
8. Complete charts, portfolio, wallet, profile, notifications and social interactions.
9. Run mobile typecheck, tests, Android build, install and emulator regression checks.

This audit is a source-code baseline, not a claim that any workflow has passed runtime verification.
