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
- PR #26 was later reconciled through direct master changes to the equal-share backend, fan-out lifecycle, tests, and web/mobile copy; the latest open-PR scan returned no open pull requests.


## Reconciliation pass — 2026-11-29 (patch-level disposition)

The 44 historical branch tips remain preserved as ancestors of `master`; the current repository scan found no open pull requests. The source-tree comparison was extended beyond commit ancestry. A path missing from the current tree is not automatically a missing feature: many historical branches use superseded repository layouts, and several branch-only files encode incompatible or unsafe architecture.

### Branch-only artifacts reviewed and deliberately not copied

- `backend/rust-axum/src/trading.rs` appears on several old branches, including broker-routing, market-selection, vector, and cleanup branches. It is a Binance USD-M-specific live-order adapter, not a broker-neutral adapter. It reads Binance secrets directly, has a live execution mode, and bypasses the current Axum risk-approved broker fan-out contract. It is intentionally not restored. The current multi-broker registry, adapter contract, paper execution, risk approval and fan-out modules remain authoritative.
- The older `backend/rust-axum-api/src/auth.rs` Firebase verifier is superseded by `backend/rust-axum/src/firebase_identity.rs`, which validates Firebase ID-token signature/issuer/audience, bounds token size, handles key rotation with a refresh lock, and checks subject/user identity and timestamps.
- The older `frontend/apps/web/src/firebaseAuth.ts` and `frontend/apps/mobile/src/firebaseAuth.ts` are superseded by the shared `frontend/packages/core/src/firebaseAuth.ts` implementation. The current web and mobile apps use the shared Firebase account/profile/API-token contract rather than separate app-specific auth modules.
- The old `feat/unified-multimarket-vector-platform` authentication and notification files implement a second phone/PIN plus custom Qoin JWT session model. That conflicts with the adopted Firebase identity boundary and is not copied. Its older notifications UI/API contract is likewise not copied over the current shared-core notification APIs and current backend notification module.
- Historical `react-native-mobile.yml` and `web-build.yml` workflows target `main` and old package scripts. The current master workflows and workspace scripts are authoritative; obsolete workflow files are not imported.
- Legacy `apps/*`, `services/*`, `frontend/mobile`, `frontend/shared/core`, and monolithic backend snapshots are older repository layouts. Their functionality is represented by the current `frontend/apps/*`, `frontend/packages/core`, and factorized `backend/rust-axum/*` structure; copying them would duplicate or regress the active workspace.
- JEPA implementation files and workflows remain retired. JEPA cleanup branches are treated as evidence for removal policy, not as a source of implementation to restore.

### Equal-share broker-routing reconciliation

The equal-share routing policy has been reconciled directly on `master` rather than importing the old Binance-only adapter:

- Multi-account allocation assigns an equal target notional to every selected account and fails closed if any selected account is ineligible.
- Consolidated routing is allowed only for a single selected account. Multi-account consolidation and any plan that leaves selected accounts unrouted are rejected at fan-out construction and lifecycle restore/validation boundaries.
- Focused tests cover equal target allocation, single-account full-notional allocation, rejection of multi-account consolidation, and lifecycle restore bypass attempts.
- Web and mobile copy now describes the same all-selected-accounts eligibility contract; it no longer implies that a multi-account plan may silently consolidate or skip accounts.

### Current reconciliation boundary

History closure is complete for the 44 historical refs. The branch-only source review found no additional compatible implementation to copy from the sampled legacy paths above. This is not a claim that every historical file blob is present in the current tree: the current tree intentionally retains the newer architecture and excludes incompatible snapshots. Exact-head CI must be checked against the latest code commit after these changes; this audit does not independently certify a new full CI run or production readiness.

The most recent repository scan returned no open pull requests. Continue making changes directly on `master`; preserve historical branch refs and do not reintroduce the retired Binance-specific live adapter, custom PIN/JWT auth stack, obsolete layouts, or JEPA.


## V1 Attend/Pulse source reconciliation — 2026-11-29

A patch-level review found the older V1 mathematical contract in `qoin/backend-completion-auth` described Attend, pressure blades and Pulse, but its serialized field claims did not match the current `qoin-vector-engine` output. Rather than copy the stale document verbatim, the current master implementation was extended additively:

- `Signal.attend` now explicitly aliases the existing row-normalized `attention` matrix.
- `Signal.pulse` exposes positive/negative pressure totals before volatility damping and score clipping.
- Feature trace pressure blades are computed from the pre-interaction attended coordinates. The OFI/open-interest interaction remains a separate contribution and is counted exactly once; the previous trace mixed the interaction into the OFI blade and also reported it separately.
- Shared API types and the React Native signal view expose the new diagnostics.
- `docs/VECTOR_ENGINE_MATHEMATICS.md` documents the formulas and distinguishes Pulse from the dampened/clipped decision vector.
- A regression test asserts Attend parity, non-negative Pulse components, Pulse net-pressure conservation and non-duplicated interaction attribution.

Source commits: `f78d1e48064ec7267c045ad661d2e42f114fbffa`, `30c5e8509d04ae76b924eee01b9982fe12434ee3`, `32e8695b07d8164660b27159caa38fae45b23951`, `ae2a9c2aae85470e6ac3aa6c274f919c8f2fe19e`, and documentation commits `af90ea11541ad6e986519d1fc7e2909f181f2b5b` plus this audit update.

Exact code-head CI on `ae2a9c2aae85470e6ac3aa6c274f919c8f2fe19e` completed successfully: Rust workspace (`46225980109`), vector-engine quality (`46225980107`), React Native (`46225980106`), container build (`46225980115`), live workspace checks (`46225980161`), Axum/Drogon/MongoDB integration (`46225980289`), and engine checks (`46225980148`) all concluded `success`. These checks ran against the code-bearing commit; later commits `af90ea1`, `3d405bf`, `e3ab558` and `9f05658` only added or updated documentation. This is exact-head code CI evidence, not a production deployment, live broker conformance test, or proof of strategy profitability.


## V2 formal ledger specification reconciliation — 2026-11-29

The branch-only `docs/versions/VERSION_2_SET_LEDGER.md` from `chore/remove-jepa-repository-wide` contained formal definitions for the causal evidence universe, condition sets, typed binary/higher-order relations, attention eligibility and append-only provenance. Its concepts were compatible with the current V2 implementation, but the document duplicated the existing implementation-specific `VERSION_2_SET_THEORETIC_ATTENTION.md`. The formal model, evidence provenance fields, evaluation constraints and ordinary-user ledger presentation have therefore been merged into that existing V2 specification instead of creating a second competing version document.

- Commit: `e3ab5587467e1789cee9338825969d2ba2da4056`.
- V1 remains the comparison baseline; V2 remains research-only and cannot submit orders or alter V1 decisions.


## Final recursive branch/tree/CI pass — 2026-11-29

The latest live GitHub scan was performed against `master` HEAD `06d0b7c945a41ff04d27635873e25c499a0ab70b` (tree `dd2831d99676f40022e411f9bc03b6aa67919535`, 240 tracked files). The repository contained 45 branch refs: `master` plus 44 historical refs.

### Branch ancestry verification

Every one of the 44 historical refs was compared directly with the current `master` using GitHub's commit comparison. Every result reported `ahead_by = 0`; all 44 branch tips are ancestors of `master`. No historical branch has unmerged commits ahead of the authoritative branch. The old refs were preserved; no new branch was created and no historical ref was deleted.

### Recursive source-tree disposition

The current `master` tree was compared with each historical branch tree. The remaining branch-only paths fall into already-reviewed, deliberately excluded classes:

- `backend/rust-axum/src/trading.rs`: legacy Binance USD-M-specific live-order adapter. It is not provider-neutral and bypasses the current broker-neutral risk/fan-out contract; do not restore it.
- `backend/rust-axum/src/broker_account_store.rs` and the old `credential_vault.rs`/custom-auth paths: frontend-supplied encrypted broker credentials or legacy credential vault contracts. They conflict with Firebase identity plus server-side deployment-environment broker credentials; do not restore them.
- JEPA sidecars, Rust modules, workflows and version documents: retired by repository policy and absent from the active master tree.
- Old `apps/*`, `services/*`, `frontend/mobile`, `frontend/web` and `frontend/shared/core` layouts: superseded by the current workspace layout; copying them would duplicate or regress current applications.
- Legacy phone/PIN and custom Qoin JWT authentication/notification UI: conflicts with the adopted Firebase identity and shared-core contract.
- Old `integrate-prs.yml` and CI workflows: targeted obsolete integration branches, `main`, or outdated package scripts; current master workflows are authoritative.
- Administrator-elevating development-tool installers: intentionally not imported without a separate security review. Existing master scripts cover the active workspace checks.
- Branch-only readiness/decision/integration notes: describe old candidate branches, incomplete PR work and old verification states; their still-relevant constraints are represented in this audit and current architecture docs. Copying them verbatim would reintroduce stale branch and completion claims.

The V1 reference research files, multi-horizon engine, V2 set-theoretic ledger, multi-market/confluence, portfolio research, derivatives, insurance, Firebase identity, server-side broker environment, paper-session and Archive/Explore implementations are represented in the current master layout. The branch-only paths above were not silently omitted: each was inspected or classified against the current architecture. No compatible branch-only executable implementation was identified that should be added without either duplicating a newer master implementation or violating an explicit architecture/security constraint.

### Exact-current-HEAD CI

All latest workflow runs below were attached to the exact `master` HEAD `06d0b7c945a41ff04d27635873e25c499a0ab70b` and completed successfully:

- `Qoin React Native` — run `46226247004`: `mobile-typecheck` passed.
- `Qoin engine checks` — run `46226246971`: Python reference tests, Rust engine tests and Firebase rules tests passed.
- `Qoin live workspace checks` — run `46226246984`: Drogon gateway, React web build, Rust engine and React Native checks passed.

The latest exact-head run list did not include the container-image, Tauri desktop packaging or a production deployment. Those are not claimed as verified by this pass. No live broker execution was performed; provider adapters remain fail-closed until individually implemented and conformance-tested.

### Result

The historical-branch port/consolidation pass is complete at the Git-history level and the source-tree audit found no remaining compatible branch-only implementation to transplant. `master` is the sole authoritative development target. This result does not mean that every obsolete historical file blob was copied: incompatible, retired and superseded implementations were deliberately excluded. Continue future implementation directly on `master` and rerun the relevant exact-head CI after any code change.
