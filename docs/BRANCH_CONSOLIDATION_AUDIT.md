# Master branch consolidation audit

Audit date: 2026-11-28  
Authoritative target: `master`  
Audited master HEAD: `eec10e4376fb4cac4535198eadc9ca827096fdd0`

## Result

The historical branch inventory was compared against the current `master` tree. The feature families below are already represented on `master`; their historical branches must not be merged wholesale because they diverged from older snapshots and would overwrite or regress newer implementations.

Verified on `master`:

- V1 vector engine and multi-horizon research.
- V2 set-theoretic attention, market-space attribution, and relationship ledger.
- Domain-neutral core, portfolio research, algorithm runtime, derivatives, and insurance crates.
- Firebase identity verification, server-side broker environment configuration, broker contracts/catalogue, paper sessions, operating cycles, and backtesting.
- Web, React Native, and desktop application structure; Archive/Explore, mechanics, and Funspot-parity styling.
- Axum route/model/handler organization and Drogon gateway separation.
- MongoDB persistence, Docker Compose configuration, and CI workflow definitions.

## Historical branch families reviewed

The repository's listed historical refs were compared with `master`, including:

- Repository/layout and frontend/backend branches: `backend`, `frontend`, `organized-monorepo`, `chore/explicit-frontend-backend-layout`.
- JEPA retirement and old research branches: `chore/remove-jepa-from-v2`, `chore/remove-jepa-repository-wide`, `version-2-jepa-axum-integration`, `version-2-jepa-world-model`, `research-loss-optimization`.
- Vector, market-space, and multi-market branches: `feat/mongodb-edge-strategy-map`, `feat/multi-horizon-research-engine`, `feat/shared-market-vector-space`, `feat/unified-multimarket-vector-platform`, `feature/functional-multimarket-confluence`, `feature/axon-historical-vector-snapshots`, `version-1-loss-optimization`, `version-1-vector-baseline`, `version-2-set-theoretic-attention`.
- Backend/auth/broker/integration branches: `feat/dynamic-broker-registry`, `feat/firebase-users-env-broker-auth`, `qoin/backend-completion`, `qoin/backend-completion-auth`, `qoin/backend-completion-brokers`, `qoin/backend-completion-integrated`, `qoin/backend-vector-alignment-fix`, `qoin/full-integration-rework`, `qoin/full-integration-rework-paper`, `qoin/integration-chain`, `qoin/integration-completion`, `qoin/live-market-feeds-default-on`, `qoin-hardening`, `hardening/research-safety-gates`, `refactor/deterministic-engine-auditability`.
- UI/product/adjacent suites: `feat/exchange-market-selection-ui`, `feat/funspot-inspired-archive-feed-portfolio-ui`, `feat/qoin-auth-engine-card-display`, `feat/qoin-funspot-blue-archive-explore`, `qoin-archive-explore-vector-ui`, `qoin-equal-broker-routing-policy`, `qoin/frontend-completion`, `qoin/funspot-exact-ui`, `qoin/derivatives-suite`, `qoin/insurance-suite`.
- `main` was also compared; it is divergent and substantially behind the current `master` history. Do not merge it wholesale.

## Spot-check evidence

The following source files are byte-identical between `master` and their historical feature refs:

- `backend/rust-axum/crates/qoin-insurance/src/lib.rs` from `qoin/insurance-suite`.
- `backend/rust-axum/crates/qoin-derivatives/src/lib.rs` from `qoin/derivatives-suite`.
- `backend/rust-axum/src/broker_env.rs` from `feat/firebase-users-env-broker-auth`.
- `backend/rust-axum/crates/qoin-set-theoretic-attention/src/lib.rs` from `version-2-set-theoretic-attention`.
- `frontend/apps/web/src/funspot-parity.css` from `qoin/funspot-exact-ui`.

Other sampled files differ because `master` contains later, larger implementations; examples include the mobile Archive/Explore screen, multi-horizon engine, confluence/features modules, and Axon historical-vector bridge. Those newer master copies are authoritative; the older branch copies are not replacements.

## Deliberately not imported

- JEPA branches and artifacts: JEPA is retired by repository policy.
- Historical setup scripts that request administrator elevation: not imported without a separate security review; current cross-platform backend check scripts already exist on `master`.
- Old monorepo/layout snapshots and divergent PR heads: not merged wholesale where the current tree already contains later implementations.

## Verification boundary

This audit establishes source-tree presence and selected exact-blob equivalence, not successful compilation or runtime acceptance. The combined-status endpoint exposed no status checks for the audited master HEAD at audit time. Run the current master CI matrix before describing the repository as fully verified or production-ready.

## Operating rule

Continue development directly on `master`. For any newly discovered branch-only change, compare its exact patch with the current master implementation, port only a demonstrably missing and compatible change, then run the narrow tests and full relevant CI. Preserve historical refs; do not force-reset or delete them as part of consolidation.


## Reconciliation pass — 2026-11-29

A history-closure commit was created on `master`:

- Commit: `2d9735392168733453b02dbddcbe61c4d1839d91`
- First parent: previous `master` HEAD `33ac824df08f8f840d34088f401bcc2c6ac285fb`
- Tree: unchanged from the previous `master` tree (`93185ad1ad58c24527e9fd2937b13ea285a719f3`)
- Additional parents: all 44 historical branch tips, including `main`, both JEPA implementation branches, and the retired layout snapshots.

The repository had 45 branch refs at this scan: `master` plus 44 historical refs. The earlier count of 43 referred to branches with divergence; one additional historical ref was already behind. All 44 historical tips are now ancestors of `master`. A fresh comparison of every historical branch against `master` returned `ahead_by = 0` for all 44 branches.

This is **history consolidation**, not a claim that every historical file version was copied into the current tree. The master tree was deliberately preserved to avoid regressing the newer factorized Axum routes/handlers, current React application, broker environment-auth boundary, and paper-only execution safeguards. Branch-only legacy credential-vault/sealed-box code, alternate PIN/JWT auth, old monolithic trading modules, obsolete frontend layouts, and JEPA implementation artifacts were not reintroduced. The V2 cross-symbol relation guard and the major research, portfolio, derivatives, insurance, Firebase, and Archive/Explore feature families are already represented in the current tree.

The source-tree review is still a reconciliation audit, not a passing build/test matrix. Exact-head CI and runtime checks remain required before claiming release verification.


## Verification update — 2026-11-29

Current master HEAD before this audit update: `60d8a2e287cff84188a942d77cbd7f391196b815`.

The master-only workflow audit found a legacy paper-PDF workflow still listening to `main` and explicitly pushing generated output to `main`. It was corrected in two commits (`df1c69f08542ed3365bf81c2fb43b686e9470cec`, `122666a781942cfce79db18bcb76f49a3be0d4de`) to use `master` for push/PR filters, checkout, and generated-PDF push. The workflow then generated and committed the PDF successfully (`98ea484476ef474ad7b163e08b1da1819ed822ff)). The backlog's remaining `main` merge wording was changed to `master` in `60d8a2e287cff84188a942d77cbd7f391196b815`.

Exact-head CI on code commit `122666a781942cfce79db18bcb76f49a3be0d4de` completed successfully:

- Qoin live workspace: Rust workspace tests, React web build, React Native typecheck, and Drogon gateway build all passed.
- Qoin engine checks: Rust engine tests, Firebase Firestore rules tests, Python reference tests, and event-schema JSON validation all passed.
- Qoin React Native typecheck passed.
- Qoin research PDF render-and-commit workflow passed.

These results verify the checked paths above on that code commit. They do not claim that the separate container-image build, desktop packaging matrix, or a production deployment was run by this pass. The PDF and backlog commits after the tested code commit changed generated/documentation content only.


Repository setting boundary: checked-in workflows and repository policy now point to `master`, but GitHub repository metadata still identifies `main` as the default branch. The available GitHub actions in this session do not expose the repository-settings mutation needed to change that default. Until an administrator changes Settings → General → Default branch to `master`, GitHub may still propose `main` as the default PR base even though `master` is the only authoritative code branch.


## Pull-request disposition — 2026-11-29

- PRs #29, #28 and #32 were recognized by GitHub as merged when their branch tips became parents of the master history-closure commit. Their current master tree remains authoritative; this was not a verbatim file-tree import.
- Historical PRs #25, #27, #18, #17, #16, #12, #13 and #2 were closed as superseded, with a disposition recorded in each PR body. Their heads are ancestors of `master`; their older snapshots were not allowed to replace newer master implementations.
- PR #26 remains open as the sole unresolved policy item. Its V2 cross-symbol relation guard is already present on `master`, but its equal-share UI copy conflicts with the current capital-aware backend planner, which may explicitly consolidate and records unrouted accounts. The backend, API, and web/mobile contract must be changed together before accepting equal-share-only routing; copying its UI text alone would be misleading.
