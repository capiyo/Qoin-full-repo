# Qoin product-experience redesign

**Status:** page-by-page visual proposal and interactive static mockup created; production UI implementation is committed on `master`, with automated verification pending.  
**Target branch:** `master`  
**Mockup:** [Interactive page-by-page preview](./qoin-product-experience-preview.html)

## Product promise

Qoin is a research workspace that helps a person understand an instrument, inspect what an algorithm observes, examine evidence and uncertainty, and review risk before taking any protected action. The interface must not imply that an algorithm guarantees a return or that a live research state is an executable order.

## What the current implementation already provides

The redesign must preserve and explain existing source-backed capabilities:

- Instrument registry and market filters.
- Provider market state and event stream.
- Versioned algorithm catalogue and stored decisions.
- Seven-feature vector state, attention weights, feature trace and resultant decision vector.
- V2 set/measure ledger, relations and persisted evidence.
- Historical event replay with fee, slippage, latency and market-impact assumptions.
- News and macro calendar where providers are configured.
- Firebase Google authentication, per-user Archive, notifications and broker-readiness checks.

The design must not synthesize quotes, event histories, backtest results, feature contributions, confidence values, or algorithm performance.

## Baseline audit before implementation

The initial audit was performed against `b8f1ecee3de03cc640f0b5a4d5a7419f88f9a20d`. It identified the following gaps, which this redesign is intended to close:

1. Explore needed to be the default landing page.
2. Guest Archive and desktop sidebar must not contain a permanent Google sign-in button.
3. Account-only pages and actions must request authentication only after the user explicitly chooses them.
4. Public instrument overviews and research must be inspectable without authentication.
5. Instrument research should be a page-level workspace with browser history and deep links, not a blocking modal.
6. Instrument cards should lead with the approach purpose, evidence state, contributing inputs and risk checks; raw coordinates belong in technical detail.
7. Advanced broker, allocation, operating-cycle and portfolio tools should be grouped away from the first-time discovery path.

## Information architecture

### Global shell

- **AppHeader:** Qoin mark, current page context, optional search entry, authenticated notification access and account/avatar menu.
- **Primary navigation:** Archive and Explore only. Keep the floating navigation on small screens and a restrained desktop navigation treatment.
- **Explore:** default public landing page.
- **Archive:** private saved research; a guest sees a short explanation and a route back to Explore, never a sign-in prompt.
- **Instrument research:** public, deep-linkable page.
- **Mechanics:** public explanation of source-backed algorithm calculations.
- **Backtest:** historical replay; do not label it as live trading.
- **Live research:** latest source-backed observations; explicitly distinct from live execution.
- **Decision insight:** supporting evidence, counter-evidence, data quality, uncertainty, risks and invalidation context.
- **Profile and Notifications:** private account pages; authentication is requested only when a guest explicitly opens them.

### First-time journey

1. Explore the published instrument registry.
2. Open a public instrument overview.
3. Read what the instrument represents and inspect provider freshness.
4. Compare available algorithm cards.
5. Open mechanics to understand variables and calculations.
6. Switch between Live research and Backtest.
7. Review the decision insight and risk context.
8. Choose whether to save research or continue to a protected action.

## Screen design specifications

### Explore

- Start with a compact, direct explanation: “Understand the market before you act.”
- Keep search and market-category filters immediately visible.
- Use instrument tiles with identity, market/venue, quote freshness and research availability.
- Use actual registry entries only. Empty/loading/unavailable states explain why no instruments appear.
- Put educational guidance beside discovery, not in a blocking onboarding wizard.
- Move advanced broker and operating-cycle configuration away from the first screen and behind a clearly named advanced/research operations area.

### Archive

- Authenticated: saved instruments, saved algorithm selections, last research access and a simple remove/reopen action.
- Guest: explain that Archive is private, with one action to return to Explore. No Google button or modal until the user attempts to save or access private data.
- Never seed a guest Archive with default saved instruments.

### Instrument overview

- Header: instrument name, symbol, asset class, venue and provider.
- Snapshot: latest available price, timestamp, freshness and source status. Unknown fields show “—”.
- Plain-language instrument description.
- Research approach cards.
- Data quality and risk context.
- Save-to-Archive action is protected; opening the overview is not.

### Algorithm cards

Each card represents an approach, not an AI brand/model. Display:
- Purpose in ordinary language.
- What it examines and required inputs.
- Current evidence state: observed, waiting, stale or unavailable.
- Short, source-backed explanation of its current output, if one exists.
- Important limitations and risk context.
- Live research / Backtest switch.
- Mechanics action.

Raw vector coordinates, feature names and implementation version are available in expandable technical detail, not as the primary headline. Algorithm selection for a guest may be ephemeral; persisting a personal selection is an account action.

### Mechanics

- Display the exact persisted backend output and its timestamp.
- Explain vector state and spacing, Pulse, Attend, pressure-blade contributions, feature relationships and the set/measure ledger.
- Put a plain-language sentence next to every technical term.
- Visualizations use the actual returned values. If values are absent, render a labelled unavailable state, not a fabricated zero or placeholder chart.
- Explain that attention weights and feature associations are not proof of causation.

### Backtest

- Make the historical period, stored-event coverage, algorithm version and execution assumptions explicit.
- Show net return, drawdown, fills, win rate and risk-adjusted measures only if the replay API actually calculates them.
- Include missing-event gaps, costs and stress scenarios.
- Clearly label the result as a historical simulation, not a forecast.
- A research replay should not be conflated with an order submission. If the current API requires authentication, surface that as a specific capability limitation and do not pretend the replay is public.

### Live research

- Display the actual latest provider event, event timestamp, data age, market state and stored algorithm decision.
- Distinguish “live data” from “live execution”.
- Show waiting, stale, disconnected and unavailable states as first-class UI states.

### Decision insight

Organize the explanation into:
- What the engine observed.
- Evidence supporting the assessment.
- Evidence that conflicts with it.
- Data quality and freshness.
- Risk and uncertainty.
- Conditions that could invalidate the assessment.
- What the user should verify before any protected action.

Never turn a WAIT or missing-data state into a BUY/SELL recommendation. Never describe magnitude as probability or confidence unless the backend explicitly defines and calibrates it.

### Profile and Notifications

- Authenticated profile: identity, preferences, security and sign-out.
- Authenticated notifications: event summary, timestamp, read state and details on demand.
- Guest access to either private page triggers the Google dialog only after the explicit navigation action.

## Authentication interaction contract

Google authentication is initiated only by a user action.

Protected actions include saving/removing private Archive entries, accessing private profile or notifications, persisting account-specific settings, and any authenticated trading action. The modal must say why sign-in is needed, preserve the current route and selected instrument, and resume the requested action after successful sign-in.

Public Explore, instrument overviews, mechanics and explanatory research should remain available to guests. Do not show a Google button in the homepage shell, the guest Archive empty state, or a permanent guest sidebar.

## Visual system

- Background: `#0E1612`
- Surface: `#14231B`
- Outline: `#244B33`
- Accent: `#9DE4B0`
- Use high-contrast text, clear type hierarchy, restrained card radii, subtle surface separation and generous spacing.
- Avoid exchange-terminal density, decorative charts, aggressive red/green trading cues, excessive glow and oversized empty hero areas.
- Use consistent loading, empty, stale, error and unavailable states.

## Component and code migration map

Current web application logic is concentrated in `frontend/apps/web/src/App.tsx` (large monolithic component) and `styles.css`. Existing domain and data operations live in `frontend/packages/core/src`; React Native has a separate Archive/Explore implementation in `frontend/apps/mobile/src/screens/ArchiveExploreScreen.tsx`.

Recommended implementation sequence:

1. Extract the shell, navigation and auth gate without changing API contracts.
2. Separate Explore, Archive, instrument overview, mechanics, backtest, live and insight into page-level components.
3. Refactor `InstrumentCard` into a research approach card with progressive disclosure.
4. Move broker configuration, operating-cycle controls and advanced portfolio tooling out of the first-time Explore path.
5. Reuse the existing `@qoin/core` data contracts and Firebase Google auth; do not duplicate backend calculations in the UI.
6. Align the React Native Archive/Explore experience with the same navigation and language without forcing a wholesale mobile rewrite.

## Mockup notes

The interactive HTML preview is a layout and interaction study, not a production data client. All unavailable financial values are deliberately shown as em dashes or explicitly unavailable states. The Google dialog in the preview is a visual-only demonstration; it does not authenticate anyone.

## Acceptance criteria

- Explore is the default landing tab.
- No Google sign-in button is displayed automatically on Explore, Archive or the global shell.
- Guests can open public instrument overviews and mechanics.
- Private Archive remains user-scoped and empty for guests.
- Authentication opens only after a protected action is explicitly selected.
- Closing authentication returns to the same page and preserves the pending action.
- Live and Backtest remain visually and semantically distinct.
- Mechanics and decision insight use actual backend values and timestamps.
- No fabricated prices, returns, win rates, confidence scores or signals.
- Web and mobile use the same Qoin visual language.
- Existing Axum, Drogon, MongoDB and shared-core contracts remain intact.


## Implementation status and setup notes

The first implementation pass now applies the research-first shell and guest access rules to both web and native clients:

- Explore is the default landing tab.
- Public instrument inspection, Live research and historical replay do not force authentication.
- Archive saving, private profile/notifications, algorithm preference persistence and account-only operations remain protected.
- Protected account actions open Google authentication only after the user selects them; pending Archive, algorithm and account-page actions are resumed after authentication.
- The web client uses Firebase Google popup authentication.
- The native client uses Expo Auth Session to obtain a Google ID token and Firebase `signInWithCredential`.

For native Google sign-in, copy `frontend/apps/mobile/.env.example` to the local mobile environment file and supply:

- `EXPO_PUBLIC_GOOGLE_WEB_CLIENT_ID`
- `EXPO_PUBLIC_GOOGLE_ANDROID_CLIENT_ID`
- `EXPO_PUBLIC_GOOGLE_IOS_CLIENT_ID`

Create the OAuth clients in the same Google Cloud project as Firebase Authentication. The Android client must match the app package and signing certificate; the iOS client must match the app's registered bundle identifier. Enable Google as a provider in Firebase Authentication. Do not commit client secrets; OAuth client IDs are public application identifiers.

The static preview is also copied to `frontend/apps/web/public/qoin-design-preview.html`, so Vite serves it at `/qoin-design-preview.html` in local development and the built web app. It remains explicitly labelled as a design preview and does not perform authentication or request market data.

### Follow-up implementation pass

The current `master` implementation extends the initial pass:

- Web instrument routes now render as full research pages rather than a centered modal. The route remains deep-linkable under `/app/instrument/:symbol/vector` and `/app/instrument/:symbol/backtest`; returning from the page restores the Archive or Explore tab that opened it.
- The instrument page has explicit Live research / Backtest controls and an Archive action in its page header.
- Instrument-specific research approach cards show the published method description, declared risk profile, validation state and required inputs. Choosing a personal default remains an authenticated action.
- Instrument cards on web and native lead with the selected research approach, its plain-language purpose, the stored assessment (when available), recorded top feature contributions and reported spread/freshness gates. Technical magnitude and vector coordinates are moved behind expandable detail on web.
- Web authentication copy is contextual to the protected action (saving/removing an Archive item, selecting a personal default, profile, notifications or avatar). The modal remains the only place where the Google sign-in button is rendered.
- Dismissing the Google dialog cancels the pending protected action; successful authentication resumes it. Guest menus do not expose private Notifications navigation. Profile preferences use the existing account-backed notification-preferences API.
- Missing attention weights and missing contribution inputs render as unavailable rather than being silently converted to zero.
- Native protected-action alerts now explain the specific action that requires a Google account; guest Archive remains an explanation-only empty state.
- The page-by-page preview covers Explore, Archive, instrument overview, mechanics, Backtest, Live, decision insight, profile, notifications and the explicit sign-in state. It remains a static interaction study, not a live data client.

The implementation does not add a broker execution path. Live means current research observations, not live order execution. Catalogue metadata and historical replay results are displayed only when returned by the existing APIs.
