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

Every command in this ledger is **NOT RUN**. Run the exact commands for each commit after reviewing it. Lint commands are listed for completeness but are NOT CONFIGURED in the current web/mobile packages.

- `71c5ed17` — core Mechanics model, types, selection/motion and initial tests:
  - `pnpm --filter @qoin/core exec tsc --noEmit -p tsconfig.json`
  - `pnpm --filter @qoin/core exec node --experimental-strip-types --test tests/mechanics.test.mjs`
- `3a7a0fda` — deterministic payload-derived grid layout: the same two `@qoin/core` commands above.
- `7795809a` — web/Tauri Canvas screen:
  - `pnpm --filter @qoin/react-web exec tsc --noEmit -p tsconfig.json`
  - `pnpm --filter @qoin/react-web exec eslint src --max-warnings 0` (NOT CONFIGURED)
  - `pnpm --filter @qoin/react-web build`
  - `pnpm --filter @qoin/core exec node --experimental-strip-types --test tests/mechanics.test.mjs`
  - `pnpm --filter @qoin/desktop tauri:build`
- `e8560a4c` — web component import correction: run the same five commands listed for `7795809a`.
- `de73d0cd` — React Native SVG screen and floating navigation:
  - `pnpm --filter @qoin/mobile exec tsc --noEmit -p tsconfig.json`
  - `pnpm --filter @qoin/mobile exec eslint src --max-warnings 0` (NOT CONFIGURED)
  - `pnpm --filter @qoin/mobile exec expo export --platform all`
  - `pnpm --filter @qoin/core exec node --experimental-strip-types --test tests/mechanics.test.mjs`
- `bdbb4c56` — remove duplicated legacy mechanics calculations:
  - `pnpm --filter @qoin/react-web exec tsc --noEmit -p tsconfig.json`
  - `pnpm --filter @qoin/react-web exec eslint src --max-warnings 0` (NOT CONFIGURED)
  - `pnpm --filter @qoin/react-web build`
  - `pnpm --filter @qoin/mobile exec tsc --noEmit -p tsconfig.json`
  - `pnpm --filter @qoin/mobile exec eslint src --max-warnings 0` (NOT CONFIGURED)
  - `pnpm --filter @qoin/mobile exec expo export --platform all`
  - `pnpm --filter @qoin/desktop tauri:build`
  - `pnpm --filter @qoin/core exec node --experimental-strip-types --test tests/mechanics.test.mjs`
- `e24fbdfb` — layout golden test and initial-render guards:
  - `pnpm --filter @qoin/core exec tsc --noEmit -p tsconfig.json`
  - `pnpm --filter @qoin/core exec node --experimental-strip-types --test tests/mechanics.test.mjs`
- `a780cf26` — correct static source-guard test expressions: run the same two `@qoin/core` commands listed for `e24fbdfb`.
- `9098654e` — additive V2 variable names and relationship rendering support: run the same two `@qoin/core` commands listed for `e24fbdfb`.
- `96a2ea77` — add UI decisions and initial verification documentation: documentation-only; no code verification command.
- `4d8ae8dc` — centralize motion pacing decisions in core and consume them on web/mobile:
  - `pnpm --filter @qoin/core exec tsc --noEmit -p tsconfig.json`
  - `pnpm --filter @qoin/core exec node --experimental-strip-types --test tests/mechanics.test.mjs`
  - `pnpm --filter @qoin/react-web exec tsc --noEmit -p tsconfig.json`
  - `pnpm --filter @qoin/react-web build`
  - `pnpm --filter @qoin/mobile exec tsc --noEmit -p tsconfig.json`
  - `pnpm --filter @qoin/mobile exec expo export --platform all`
  - `pnpm --filter @qoin/desktop tauri:build`
- `5f6490d7` — remove dangling references to retired renderers and market-vector reads:
  - `pnpm --filter @qoin/react-web exec tsc --noEmit -p tsconfig.json`
  - `pnpm --filter @qoin/react-web build`
  - `pnpm --filter @qoin/mobile exec tsc --noEmit -p tsconfig.json`
  - `pnpm --filter @qoin/mobile exec expo export --platform all`
  - `pnpm --filter @qoin/desktop tauri:build`
  - `pnpm --filter @qoin/core exec node --experimental-strip-types --test tests/mechanics.test.mjs`
- `62fbdc34` — remove obsolete market-vector state from instrument routes: run the same six commands listed for `5f6490d7`.
- `0a45ad48` — extend this verification ledger: documentation-only; no code verification command.
- `6dfe0052` — type optional spacing and dynamic composition payload fields:
  - `pnpm --filter @qoin/core exec tsc --noEmit -p tsconfig.json`
  - `pnpm --filter @qoin/core exec node --experimental-strip-types --test tests/mechanics.test.mjs`
- `8c071c7c` — centralize vector hit testing and selection targeting:
  - `pnpm --filter @qoin/core exec tsc --noEmit -p tsconfig.json`
  - `pnpm --filter @qoin/react-web exec tsc --noEmit -p tsconfig.json`
  - `pnpm --filter @qoin/react-web build`
  - `pnpm --filter @qoin/core exec node --experimental-strip-types --test tests/mechanics.test.mjs`
- `6aea254b` — pin shared positions with a golden fixture:
  - `pnpm --filter @qoin/core exec tsc --noEmit -p tsconfig.json`
  - `pnpm --filter @qoin/core exec node --experimental-strip-types --test tests/mechanics.test.mjs`
- `aa34bf79` — expand the per-commit verification ledger: documentation-only; no code verification command.

- `6ea5dfb9` — scale labels for larger payloads:
  - `pnpm --filter @qoin/react-web exec tsc --noEmit -p tsconfig.json`
  - `pnpm --filter @qoin/react-web build`
  - `pnpm --filter @qoin/mobile exec tsc --noEmit -p tsconfig.json`
  - `pnpm --filter @qoin/mobile exec expo export --platform all`
  - `pnpm --filter @qoin/desktop tauri:build`
  - `pnpm --filter @qoin/core exec node --experimental-strip-types --test tests/mechanics.test.mjs`

- `79add7c8` — extend the ledger with core typing, selection and golden-test commits: documentation-only; no code verification command.
- `f1da18e4` — make layout and wire ordering locale-independent:
  - `pnpm --filter @qoin/core exec tsc --noEmit -p tsconfig.json`
  - `pnpm --filter @qoin/core exec node --experimental-strip-types --test tests/mechanics.test.mjs`
- `a682707b` — make interpolation test use a genuinely changed frame:
  - `pnpm --filter @qoin/core exec tsc --noEmit -p tsconfig.json`
  - `pnpm --filter @qoin/core exec node --experimental-strip-types --test tests/mechanics.test.mjs`
- `ed98b015` — test stale freeze during motion and reconnect from the frozen frame:
  - `pnpm --filter @qoin/core exec tsc --noEmit -p tsconfig.json`
  - `pnpm --filter @qoin/core exec node --experimental-strip-types --test tests/mechanics.test.mjs`

- `8aa482d4` — extend the commit ledger with final motion and test commits: documentation-only; no code verification command.
- `4c6582e9` — clarify React Native vector opacity rendering:
  - `pnpm --filter @qoin/mobile exec tsc --noEmit -p tsconfig.json`
  - `pnpm --filter @qoin/mobile exec expo export --platform all`
  - `pnpm --filter @qoin/core exec node --experimental-strip-types --test tests/mechanics.test.mjs`

- `04ae13d9` — snap in-flight frames when reduced motion is enabled:
  - `pnpm --filter @qoin/core exec tsc --noEmit -p tsconfig.json`
  - `pnpm --filter @qoin/react-web exec tsc --noEmit -p tsconfig.json`
  - `pnpm --filter @qoin/core exec node --experimental-strip-types --test tests/mechanics.test.mjs`

- `2be71e7c` — render explicit source-leading and target-leading adaptive lagged relationships without synthesizing reverse wires:
  - `pnpm --filter @qoin/core exec tsc --noEmit -p tsconfig.json`
  - `pnpm --filter @qoin/core exec node --experimental-strip-types --test tests/mechanics.test.mjs`
- `f97a330a` — cover directional adaptive lagged relationships and aggregate-weight precedence:
  - `pnpm --filter @qoin/core exec tsc --noEmit -p tsconfig.json`
  - `pnpm --filter @qoin/core exec node --experimental-strip-types --test tests/mechanics.test.mjs`
- `15b46d7d` — document the explicit adaptive lagged wire direction rule: documentation-only; no code verification command.
- `352c99a2` — guard the shared core layout contract across web, mobile and Tauri renderers:
  - `pnpm --filter @qoin/core exec tsc --noEmit -p tsconfig.json`
  - `pnpm --filter @qoin/core exec node --experimental-strip-types --test tests/mechanics.test.mjs`

## Verification record

| Package | Typecheck | Lint | Build | Tests |
|---|---|---|---|---|
| `@qoin/core` | NOT RUN | No lint script configured | No standalone build script | NOT RUN |
| `@qoin/react-web` | NOT RUN | NOT CONFIGURED / NOT RUN | NOT RUN | No browser test runner; core tests NOT RUN |
| `@qoin/mobile` | NOT RUN | NOT CONFIGURED / NOT RUN | NOT RUN | No RN test runner; core tests NOT RUN |
| `@qoin/desktop` | Web UI typecheck NOT RUN | Web UI lint NOT CONFIGURED | NOT RUN | No desktop UI test runner; core tests NOT RUN |
