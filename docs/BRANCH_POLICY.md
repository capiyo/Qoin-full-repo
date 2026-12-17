# Qoin branch policy

## Authoritative branch

`master` is the sole authoritative development, integration, verification, and release branch for Qoin.

Repository setting note: the GitHub repository metadata still reports `main` as its default branch. All checked-in CI workflows now target `master`, but the default-branch setting itself must be changed to `master` in GitHub repository Settings before GitHub will default new PRs and branch-based browsing to `master`.

## Required workflow

- Make all new changes directly on `master`.
- Do not create feature, fix, integration, release, or temporary branches.
- Do not use pull requests as a parallel development workflow.
- Port any valid work from historical branches into `master` by reviewing its actual diff against the current `master`, then applying only changes that are not already present and do not regress current architecture or safety.
- Never merge a historical branch wholesale solely because it contains commits absent from `master`; historical branches may be stale, divergent, or superseded.
- Keep `master` buildable and run the relevant tests after each coherent integration.
- Update documentation and CI in the same `master` change when implementation or repository policy changes.

## Architecture and safety constraints

- Rust/Axum owns the sole active state-paced live-event, window, decision and risk pipeline. The seven-force vector engine is a signal primitive used by that pipeline, not a parallel live path.
- C++/Drogon remains the HTTP/WebSocket gateway, not a second decision engine.
- MongoDB remains the durable application/financial persistence layer, but must not receive append-only live market events, legacy market snapshots/vectors, relationship-ledger rows, or detailed research/backtest archives. Persist compact state-paced checkpoints, decisions, positions and bounded run metadata only, alongside required auth, wallet, payment and execution records.
- Web, mobile, and desktop clients consume shared contracts and do not implement authoritative decisions.
- The state-paced engine is the only active live-event decision orchestrator. It owns bounded in-memory rolling state, 5-minute summaries, a 12-window ring, checkpoint recovery and decision persistence. The deterministic seven-force engine supplies its signal calculations. Adaptive set-theoretic learning is checkpointed shadow state only; relationship-ledger writes and legacy V2 replay are retired.
- JEPA is retired and must not be reintroduced.
- **Full-money live automated trading is a mandatory product capability. It must be implemented as an enableable production path and must not be permanently disabled or paper-only.** Production dispatch remains fail-closed by default and requires explicit user authorization plus verified provider/account, funding, risk, protective-order and reconciliation gates.
- Never submit real-money orders during tests; use mocks and broker sandboxes.
- Broker credentials must remain server-side; user identity must be verified through the configured authentication boundary.

## Historical branch handling

The former `state-paced-engine` branch is historical reference material only; all ongoing development, integration, verification and deployment happen on `master`. Before porting any change, verify whether it is already present in `master`, whether a later implementation supersedes it, and whether its tests and security assumptions remain valid. Preserve useful history in Git; do not delete or rewrite historical refs as part of routine consolidation.

## Completion standard

A change is considered integrated only when its implementation, tests, documentation, and required CI checks are present on `master`. A branch name, open pull request, draft description, or unverified CI run is not evidence of completion.
