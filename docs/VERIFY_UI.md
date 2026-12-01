# Qoin Mechanics UI verification

**Status: NOT RUN**

All commands below are instructions for the maintainer. None has been executed by this implementation session. No build, typecheck, lint, install or test result is claimed.

Repository package manager: `pnpm@9.12.0`.

## Verification commands by package

### Shared core — `@qoin/core`

Typecheck:

```sh
pnpm --filter @qoin/core exec tsc --noEmit -p tsconfig.json
```

Tests:

```sh
pnpm --filter @qoin/core exec node --experimental-strip-types --test tests/mechanics.test.mjs
```

Pass criteria: TypeScript exits 0 with no diagnostics. Node's test runner reports all Mechanics tests passing, including deterministic golden positions, 7/20/40-variable frames, additive V2 variables, wire cutoff, motion-only-on-change, settled interpolation, stale freeze/resume, selection state and initial-render guards.

### Web — `@qoin/react-web`

Typecheck:

```sh
pnpm --filter @qoin/react-web exec tsc --noEmit -p tsconfig.json
```

Lint command (NOT CONFIGURED in the current package; there is no declared ESLint dependency/config or package lint script):

```sh
pnpm --filter @qoin/react-web exec eslint src --max-warnings 0
```

Build:

```sh
pnpm --filter @qoin/react-web build
```

Tests: there is no web component test runner configured in this package. Run the shared core Mechanics suite above; it includes static first-render guards for the web and mobile screen components. Complete the manual browser checks below.

Pass criteria: typecheck exits 0; once ESLint is configured, lint exits 0 with no warnings; build exits 0 and Vite produces the web distribution. The core test runner reports all tests passing.

### Mobile — `@qoin/mobile`

Typecheck:

```sh
pnpm --filter @qoin/mobile exec tsc --noEmit -p tsconfig.json
```

Lint command (NOT CONFIGURED in the current package; there is no declared ESLint dependency/config or package lint script):

```sh
pnpm --filter @qoin/mobile exec eslint src --max-warnings 0
```

Build/export:

```sh
pnpm --filter @qoin/mobile exec expo export --platform all
```

Tests: there is no React Native component test runner configured in this package. Run the shared core Mechanics suite above; it includes static first-render guards for the mobile screen component. Complete the manual device checks below.

Pass criteria: typecheck exits 0; once ESLint is configured, lint exits 0 with no warnings; Expo export exits 0 for the requested platforms. The core test runner reports all tests passing.

### Desktop/Tauri — `@qoin/desktop`

The desktop package is the Tauri host; its Mechanics UI is the web application in `@qoin/react-web`. Therefore, the desktop UI typecheck and lint are the web package commands above. There is no separate desktop TypeScript project or UI test runner configured.

Desktop UI typecheck:

```sh
pnpm --filter @qoin/react-web exec tsc --noEmit -p tsconfig.json
```

Desktop UI lint (same NOT CONFIGURED web lint command):

```sh
pnpm --filter @qoin/react-web exec eslint src --max-warnings 0
```

Desktop build:

```sh
pnpm --filter @qoin/desktop tauri:build
```

Desktop UI tests: run the shared core Mechanics suite above. The Tauri Rust host is outside this UI-only change and is not modified by these commits.

Pass criteria: web UI typecheck exits 0; once ESLint is configured, web UI lint exits 0 with no warnings; Tauri build exits 0 and creates its configured bundle. The core test runner reports all tests passing.

## Manual UI checks

All manual checks are **NOT RUN**.

1. Open an instrument from Archive or Explore. Mechanics appears without a title bar, subtitle, count, status badge, onboarding overlay or detail sheet.
2. Confirm the continuous canvas contains only payload-backed variables and directed payload-backed wires.
3. Confirm 7, 20 and 40-variable payloads remain readable and no variable is dropped by a top-N limit.
4. Select a vector. Its incident wires highlight, unrelated wires dim, and the bottom sheet shows only supplied details and interactions ordered by absolute wire strength.
5. Tap outside the sheet and swipe it down. Both dismiss without a confirmation dialog.
6. Select the decision strip. Confirm the decision, signed score, threshold distance, alignment, angle and magnitude use the payload and supplied diagnostics only.
7. Disconnect the stream. Confirm the canvas freezes and the strip shows STALE. Reconnect and confirm the next changed frame resumes from the frozen frame.
8. Enable reduced motion at OS/browser level. Confirm changed frames do not interpolate.
9. Confirm Archive, Explore, profile and instrument cards are unchanged.
10. On Tauri desktop, confirm Mechanics uses the same Canvas implementation and does not invoke `simulate_vector_motion`.
11. On React Native, confirm the SVG canvas, selection, detail sheet and floating Archive/Explore navigation work on device.

## Commit-by-commit verification ledger

Every entry below remains **NOT RUN**. Run the commands listed for each affected package after reviewing the corresponding commit.

| Commit | Files/concern | Required commands |
|---|---|---|
| `71c5ed17` | Core Mechanics model, types, selection/motion and initial tests | `pnpm --filter @qoin/core exec tsc --noEmit -p tsconfig.json`; `pnpm --filter @qoin/core exec node --experimental-strip-types --test tests/mechanics.test.mjs` |
| `3a7a0fda` | Deterministic payload-derived grid layout | Same two `@qoin/core` commands above |
| `7795809a` | Web/Tauri Canvas screen and styles | Web typecheck, web lint command (NOT CONFIGURED), web build, shared core test command, desktop `pnpm --filter @qoin/desktop tauri:build` |
| `e8560a4c` | Web component import cleanup | Same web/Tauri commands as `7795809a` |
| `de73d0cd` | React Native SVG screen and floating navigation | Mobile typecheck, mobile lint command (NOT CONFIGURED), mobile Expo export, shared core test command |
| `bdbb4c56` | Remove duplicated web/mobile mechanics calculations | Web typecheck/build, mobile typecheck/Expo export, desktop Tauri build, shared core test command; lint remains NOT CONFIGURED |
| `e24fbdfb` | Golden layout and initial-render test coverage | Both `@qoin/core` typecheck and test commands |
| `a780cf26` | Correct static source-guard test expressions | Both `@qoin/core` typecheck and test commands |
| `9098654e` | Additive V2 variable names and relationship rendering support | Both `@qoin/core` typecheck and test commands |
| `4d8ae8dc` | Centralize motion pacing decisions in `@qoin/core` and consume them on web/mobile | Core typecheck/tests; web and mobile typechecks/builds; desktop Tauri build |
| `5f6490d7` | Remove dangling references to retired web/mobile renderers and market-vector reads | Web/mobile typechecks and builds; desktop Tauri build; shared core tests |
| `62fbdc34` | Remove obsolete market-vector state from the instrument route | Web/mobile typechecks and builds; desktop Tauri build; shared core tests |
| `96a2ea77` | Add UI decisions and verification documentation | Documentation-only; no code verification required |

## Verification record

| Package | Typecheck | Lint | Build | Tests |
|---|---|---|---|---|
| `@qoin/core` | NOT RUN | No lint script configured | No standalone build script | NOT RUN |
| `@qoin/react-web` | NOT RUN | NOT CONFIGURED / NOT RUN | NOT RUN | No browser test runner; core tests NOT RUN |
| `@qoin/mobile` | NOT RUN | NOT CONFIGURED / NOT RUN | NOT RUN | No RN test runner; core tests NOT RUN |
| `@qoin/desktop` | Web UI typecheck NOT RUN | Web UI lint NOT CONFIGURED | NOT RUN | No desktop UI test runner; core tests NOT RUN |
