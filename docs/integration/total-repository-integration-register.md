# Qoin total repository integration register

**Baseline date:** 2026-12-23\n**Latest inspected master before the next scanner-scope commit:** `62fa3fb72cde73ea403f360902c6ec045503dd36`  
**Working branch:** `master`  
**Repository:** `capiyo/Qoin-full-repo`  
**Register status:** Initial baseline; not a completion certification.

This register is deliberately conservative. A module is not COMPLETE because its source file, route, adapter interface, catalogue entry, UI control, or deployment exists. COMPLETE requires a verified end-to-end path and passing relevant CI/integration evidence.

## End-to-end dependency chain

`Provider capability discovery → canonical instrument identity → market-data ingestion → canonical observations → scanner workers → adaptive features and relationships → signal generation → risk evaluation → owner/account selection → broker execution → verified fills → position/accounting reconciliation → outcome learning`

The chain is currently **PARTIAL**. Several individual modules exist, but the repository has not yet demonstrated the entire chain end to end for every supported provider, market and account.

## Subsystem register

| Subsystem | Main implementation areas | Dependencies connected | Consumers connected | Tests/evidence | Status |
|---|---|---|---|---|---|
| Rust Axum API and domain services | `backend/rust-axum/src/main.rs`, `handlers/`, `routes/` | Core routes and services exist; full domain integration remains to be proven | Web/mobile API coverage incomplete | Rust CI was failing on compile errors in the 2026-12-22 run; fixes committed 2026-12-23; latest CI pending | PARTIAL |
| C++ Drogon services | `backend/` Drogon gateway and service modules | Service contracts and runtime dependency need full verification | Cross-service consumers need end-to-end tests | Latest workflow pending | PARTIAL |
| Canonical instruments and provider catalogue | `market_instrument.rs`, `scanner_catalogue.rs`, `providers/` | Binance Spot/USD-M/COIN-M and selected other catalogues exist; options and broader broker coverage incomplete | Scanner and adaptive capability consumers need full coverage proof | Catalogue compile fixes committed; CI pending | PARTIAL |
| Canonical market-data ingestion | `providers/`, `scanner_hierarchy.rs`, `scanner_worker.rs` | Several provider feeds and scanner observation paths exist; universal quote ingestion and freshness guarantees unproven | Charts, adaptive engine, risk and execution need one verified canonical source | Scanner and provider tests need broader integration coverage | PARTIAL |
| Global scanner and child workers | `scanner_hierarchy.rs`, `scanner_worker.rs`, `scanner_catalogue.rs` | Hierarchy, claims, leases and fencing exist; complete provider ingestion and multi-instance recovery still need proof | Adaptive engine and account execution must consume scanner outputs consistently | Recovery/concurrency/provider-coverage matrix incomplete | PARTIAL |
| Adaptive mechanics and outcome learning | `adaptive_mechanics.rs`, `adaptive_learning.rs`, `market_vector.rs`, `handlers/mod.rs`, `state_paced.rs` | Live `handlers::ingest` builds and persists canonical market vectors, invokes the V2 checkpoint-memory learner at committed window boundaries, and stores its state in the per-instrument session checkpoint; dynamic Adaptive Mechanics also supplies the live directional decision. The legacy append-only relation-ledger replay remains opt-in; online matured labels are shadow evidence only and parameter fitting remains offline walk-forward | Live scanner reaches canonical ingestion; live decisions consume Adaptive Mechanics; V2 learned weights are not promoted into order authority. Full live/backtest parity and durable ledger recovery remain incomplete | Added a live checkpoint causal-horizon regression test in `adaptive_learning.rs`; CI for the new commits is pending | PARTIAL |
| Signal and decision pipeline | `state_paced_backtest.rs`, market mechanics and signal handlers | Decision components exist; universal live ingestion-to-signal lifecycle not proven | Risk and execution consumers require end-to-end lineage | Engine and integration CI pending | PARTIAL |
| Risk and position management | Risk, live execution and position modules | Preflight and position components exist; complete provider-native contract/quote coverage and reconciled fill flow remain | Broker execution and portfolio valuation require proof | End-to-end multi-account tests incomplete | PARTIAL |
| Broker credentials and account selection | `broker_credentials.rs`, `broker_account_management.rs`, frontend broker connect components | Encrypted credentials and purpose-specific selection exist; adapter capability and account-scoped dispatch coverage incomplete | Scanner, backtest, execution and reporting consumers need complete purpose enforcement | Broker CI pending; account management compile fixes committed | PARTIAL |
| Broker adapters and execution | `broker_contract.rs`, `broker_catalogue.rs`, `live_execution.rs` | Authorization and execution lifecycle scaffolding exist; multiple provider adapters remain explicitly non-execution-ready | Verified fills, positions and accounting are not yet universal | Adapter conformance and real provider sandbox tests incomplete | PARTIAL |
| Multi-account allocation and fan-out | Allocation and fan-out paths in backend | Account selection exists; atomic all-child preflight, ordered fan-out and reconciliation still need completion | Parent/child order and aggregate exposure paths need proof | Multi-account partial-fill/recovery matrix incomplete | PARTIAL |
| Backtesting and replay | `state_paced_backtest.rs`, `backtest_execution.rs`, `backtest_sessions.rs`, replay APIs | Streaming and state-paced simulation exist; full provider-neutral execution model and live parity remain incomplete | Adaptive engine, UI replay and reports need consistent price semantics | Causality tests exist; all-market execution realism and parity remain | PARTIAL |
| Funding, withdrawals and accounting | `broker_funding.rs`, `broker_withdrawals.rs`, `execution_accounting.rs` | Intent and verification records exist; provider-native money movement and settlement reconciliation are not established | Wallet, balances and portfolio reporting need verified settlement sources | Interrupted-transfer and ledger recovery tests incomplete | PARTIAL |
| Web application | `frontend/apps/web/` | API and account workflows exist; complete feature-to-backend and shared-state coverage not proven | Several workflows need integration verification | TypeScript fixes committed; web CI pending | PARTIAL |
| React Native | `frontend/apps/mobile/` | App and API workflows exist; parity and native lifecycle coverage incomplete | Same supported domain workflows as web remain to be verified | Scanner lifecycle type fix committed; mobile CI pending | PARTIAL |
| Tauri desktop | Desktop app and workflows | Desktop shell exists; web build and native packaging must both pass | Same backend contracts as web/mobile need proof | Latest desktop CI not yet confirmed green | PARTIAL |
| MongoDB persistence and recovery | Domain collections, indexes, migrations and repository code | MongoDB is authoritative; collection ownership, migration safety and crash recovery need a full inventory | All services must use consistent owner-scoped records | MongoDB integration and multi-instance recovery tests incomplete | PARTIAL |
| Authentication, authorization and secrets | Identity verifier, account ownership and credential modules | User auth and owner-scoped checks exist; every route, secret and provider flow requires systematic verification | All clients and background jobs | Security audit and negative authorization matrix incomplete | PARTIAL |
| CI, deployment and production operations | `.github/workflows/`, deployment configuration | Deploy workflows exist; deployment success is not application correctness | All runtime targets | New workflows triggered for the 2026-12-23 commits; queued/pending at register creation | PARTIAL |

## Confirmed implementation increments on 2026-12-23

The following changes were committed directly to `master`:

- `2783b83d` — preserve broker capability evidence identifier across MongoDB writes; correct account purpose string matching and fail-closed error response typing.
- `41b23ec7` — include Crypto Spot in the market mechanics profile catalogue.
- `0c4556e3` — persist the validated selected-account scope in scanner control state.
- `98080b19` — read checkpoint TTL metadata from MongoDB `IndexModel` fields.
- `fa1894b9` — configure scanner index names through `IndexOptions`.
- `0569d48f` — correct mutability in adaptive schema migration test.
- `d716ec8d` — handle Crypto Spot in adaptive backtest schema mapping.
- `151f3721` — convert provider-native JSON metadata into BSON and persist catalogue counts using BSON-compatible integer values.
- `290b6148` — move market-data account selection to the owning application scope and make the backtest panel use its authenticated prop.
- `b55cb4e2` — use the canonical historical timeframe field in the Exness adapter.
- `980f556e` — initialize every supported broker account purpose in the credential connection UI.
- `2065e075` — align mobile scanner stopping state with its declared lifecycle union.

These are targeted integration/build corrections, not evidence that the corresponding subsystems are complete.

## Selected-account market-data worker integration on 2026-12-23

- `2ae409b3` — connected the existing `refresh_broker_account_instrument_quotes` pipeline to a distributed leased worker. It now enumerates only durable `market_data` purpose selections, validates each exact owner/broker/account against active, verified and healthy broker-account records, and refreshes up to four accounts concurrently.
- `98ec1396` — the refresh pipeline now also calls the registered adapter's account authorization check and resolves its exact owner-scoped adapter before discovery, quote retrieval or stream setup; credential scope is not inferred from a globally registered adapter.
- `13607b9d` — IG and cTrader adapters are now registered unconditionally as stateless owner-scoped OAuth resolvers. Their existing adapters retrieve each user's grants from MongoDB, so normal users no longer need unrelated deployment-wide broker credentials merely to use account-scoped market-data discovery. Live execution remains fail-closed.
- `bb6814eb`, `a73084dc`, `e72155c1`, `561daa9b`, `2b7d8f6d`, `965d691d`, `7bc92d8d` — separated market-data authorization from trading authorization. Exness market-data reads no longer require `trading_enabled`; IG read-only account discovery no longer requires `dealingEnabled`; cTrader `SCOPE_VIEW` is accepted for market data while the trading authorization path still requires `SCOPE_TRADE`. The instrument discovery route and leased scanner worker now call the market-data authorization contract.
- `a69a4052`, `09ac9360`, `9a5ef7b8`, `cf5b3695`, `6fc656ac`, `e34e8d59`, `c384dccb` — account verification now has a safe read-only fallback: if trading authorization or financial snapshots are unsupported, the provider must separately authorize market data and return a non-empty native instrument catalogue. The account is marked `market_data_verified` only; it is not marked financially verified or trading-enabled. Market-data purpose selection and scanner eligibility accept this separate evidence, while live trading retains full active/verified/healthy/live/trading-enabled requirements. `ea79f6f5` and `52f740e3` additionally fence the read-only verification flag to linked accounts that remain active or pending verification; revoked/disabled mappings are excluded from selection, discovery and scanning. `ed9da201`, `c71e4418`, and `51505265` expose this state through the broker-account API and web credential UI, including the Market data purpose and separate status messaging. Full live-trading eligibility is unchanged. `d1ae0398` brings the same `market_data_verified` state and read-only selection messaging into React Native Settings; mobile live-trading eligibility remains restricted to fully verified live accounts. `c8096643` allows the encrypted credential vault to resolve the exact owner/account while its link is `pending_verification`, which is required for read-only provider verification. Revoked or otherwise inactive account states remain excluded, and trading still requires its separate account authorization and purpose gates. `6f30da8a` and `959168f1` extend the same separation to Alpaca: a read-only account may verify market-data access when active and unblocked, even when `trading_blocked=true`; this does not enable order submission. `48795283` and `7750558a` fix the registry adapter's read-only verification path: it now creates the owner-scoped adapter from encrypted per-user API credentials before checking account permission, instead of signing requests with deployment-wide credentials. Live account verification still requires the persisted trading permission. `132a8d2a` fixes the owner-count query to use the linked testnet/mainnet account type rather than hard-coding mainnet. `1aeed28d` removes repeated signed account-permission requests from every symbol discovery/spec/quote call; the owner-scoped account is authenticated once per scanner refresh, and subsequent market-data calls use its scoped adapter and owner mapping. `5026c7aa` makes account discovery use owner-scoped read-only permission and the native instrument catalogue rather than requiring a financial account snapshot, so view-only keys can be linked without being treated as trade-enabled. `b1531254` keeps the discovery path on the concrete per-account adapter so its read-only permission method is available without trait-object downcasting. `d18b7b3a` and `35305494` allow credential linking when Binance returns a valid `canTrade=false` permission snapshot, persist `trading_enabled=false`, and return a read-only verification scope; missing permission evidence remains rejected. `e274134e` applies the same purpose separation to Binance USD-M: read-only account permission can authorize instrument discovery and quotes, while account snapshots, capabilities and all order/position operations continue to require the stricter trading authorization. `8619c890` adds a regression test proving `canTrade=false` is acceptable only for the read-only market-data permission snapshot. ## OANDA read-only market-data adapter on 2026-12-23

- `bb5c26bf`, `08880555`, `bedbac8d`, `a07fd31e`, `14fbdd7e` — added and registered an owner-scoped OANDA v20 market-data adapter using the user's encrypted API token and selected practice/live environment. It verifies the exact linked account, discovers currency instruments, retrieves batched prices, resolves quote-to-account conversion from OANDA pricing factors, caches account-scoped specs/quotes, and participates in selected-account canonical ingestion.
- ## Binance Spot user-scoped scanner registration on 2026-12-23

- `7888ba01`, `089afa56` — register the Binance Spot adapter unconditionally. Repository inspection confirmed it loads each user's encrypted API key from MongoDB and does not require deployment-wide Binance secrets; the previous environment-configuration gate prevented user-connected Spot accounts from reaching the account-scoped market-data worker.
- The adapter remains read-only: its connection record has `trading_enabled=false`, and its order, financial snapshot and reconciliation capabilities remain fail-closed. `84b51805` scopes the account mapping upsert to the authenticated owner so it cannot overwrite another user's record. `add418a8` applies owner-scoped account upserts to Exness, Alpaca and Binance USD-M credential linking as well; their existing cross-owner checks are no longer followed by a global account update. `27236e90` repairs Exness' cross-owner pre-check so it queries the global provider account identity before the owner-scoped upsert. `cffbef1a` aligns the Alpaca regression test with the read-only linking contract and separately rejects `account_blocked=true`. `59d3d242` allows active, unblocked Alpaca accounts to link when `trading_blocked=true`; the adapter can still authorize market-data reads. `5e93c7f0` ensures any market-data-only verification clears stale `account_verified`, provider financial health and `trading_enabled` flags and removes old financial snapshot timestamps, preventing an earlier live verification from surviving a downgrade. `0f9e68f8` extracts the MongoDB update document and adds a regression test asserting every live-authority field is revoked. `fe522c67` allows active read-only Exness accounts to link without trade mode; credential linking proves account identity/read access while the adapter independently enforces trading permission. `bce729e2` and `98b0d47f` stop Exness from deriving `trading_enabled` from account type alone; the provider's explicit trade mode is now required both at credential linking and every live-account authorization. Read-only market-data authorization remains independent.

The adapter is intentionally read-only: account snapshots, order submission, margin, order status and cancellation remain explicitly unsupported. Non-Forex instrument types and missing conversion rates fail closed.
- Unit coverage includes strict currency-symbol/precision parsing and OANDA quote parsing. CI is pending. `25b23f8d` and `96d07d77` close an existing cross-owner account-mapping overwrite in OANDA credential linking: the provider account is checked against its existing owner and environment before an owner-scoped upsert. `84321c21` and `7d16a223` give the adapter a dedicated HTTPS-only client with redirects disabled, preventing bearer-token forwarding to redirect targets. `d383fe5d` wraps each in-memory bearer token in a zeroizing secret container. `856362eb` moves the token into that container before any awaited account-mapping lookup, covering early-error paths too. `df8a3c4c` adds regression coverage that only the fixed practice/live OANDA HTTPS endpoints can be selected, preventing environment-driven SSRF. `24e444d5`, `0934ab3b`, and `010e1bd3` correct tick sizing to use OANDA `displayPrecision` (not pipLocation) and reuse the pricing snapshot for quote conversion and ingestion. `803904bc` also binds the sealed OANDA credential envelope to the explicitly selected account ID instead of attaching one account's payload to every account returned by the token. `da31a144` additionally prevents the same active OANDA API-token fingerprint from being linked to different Qoin owners while still allowing the same owner to link separate explicitly selected accounts.

`1007e554` removes the blanket derivative rejection in account-scoped canonical quote ingestion: derivatives now enter only when the provider's `InstrumentSpec` carries a complete validated `InstrumentDefinition`; all expiry, strike, settlement, margin, inverse and funding terms are preserved. Missing or invalid terms remain fail-closed. `979e4fc6` corrects the perpetual regression fixture to include its required cash-settlement term. CI remains pending. `4743ef9c`, `23e4000d`, `763b8510`, `14771403`, `52ac911a`, `6577ea5a`, `23310e27`, `7fc6aced`, and `6f552029` add explicit account-scoped quote-stream shutdown for Exness, IG and cTrader. The selected-account worker now compares prior catalogue accounts with the current market-data eligibility set and stops stale subscriptions, including Exness streams after credential revocation; cleanup scans the full cursor in bounded batches. `2c226c2f` tightens shutdown further: an account remains in the active stream set only after its current provider authorization and native catalogue refresh succeed, so stale verification flags cannot preserve revoked OAuth or credentials. `b1b4c97a` makes the stream-retention set depend on a successful provider authorization and catalogue result, not merely the saved selection.
- The existing pipeline persists owner/account-scoped catalogues and quotes, resolves validated `InstrumentSpec` data, uses provider-native quote batches/streams where available, and sends accepted observations through canonical engine ingestion. Freshness and coverage are tracked per account.
- Added tests proving non-market-data purposes, disabled selections, malformed account references and duplicate entries do not become worker subscriptions.
- A short-lived duplicate catalogue implementation in `6c66ce65` was removed by `65959d9b` after repository inspection found the existing authoritative `broker_account_instrument_catalogues` and `broker_account_market_quotes` pipeline. No parallel catalogue collection remains.
- This worker still depends on a provider having a registered account-scoped adapter and valid credentials; unsupported adapters are skipped, not reported as fresh.

## Provider-coverage accuracy correction on 2026-12-23

- `e4531839` — correct the runtime broker catalogue's crypto Spot coverage contract. Repository inspection found no Coinbase Advanced Trade or Kraken provider implementation modules in the Rust backend; those entries are scaffolds, not connected canonical live feeds. The runtime catalogue now counts only Binance Spot as implemented and lists Coinbase/Kraken as candidates. A catalogue regression test enforces this distinction.
- This is a reporting correction, not an adapter implementation. Coinbase and Kraken remain NOT IMPLEMENTED for canonical ingestion.

## CI failure fixes on 2026-12-23

The workflow for `0b404f13` exposed concrete failures; these are being corrected on master:

- `b99ef873` — replace ambiguous MongoDB `IndexOptions::name(...into())` inference with explicit `String::from` values in the global scanner index definitions, and remove an unused stream-trait import.
- `740cb9cf` — remove a duplicate `CryptoSpot` match arm and make the adaptive schema market-type mapping exhaustive for Crypto Spot.
- `b7e459ff` — use the canonical historical `timeframe` field in the Exness web backtest adapter instead of the removed `exnessTimeframe` field.
- The React Native and Drogon jobs passed on `0b404f13`; web and Rust jobs failed with the above compile/type errors. The fixes require fresh CI on the new master head before being considered verified.

## Additional implementation increment on 2026-12-23

- `b3f16500` — add a regression test proving the live checkpoint learner does not label a decision before its configured forward horizon and records the matured event and realized return afterward.
- `c4372b76` — correct module comments: `handlers::ingest` already invokes the checkpoint-memory learner; only the legacy append-only relation-ledger replay remains opt-in.
- These commits do not certify online weight promotion, append-only ledger recovery, live/backtest parity, or trading readiness. CI must be checked against the current master head.

## Verification rules

1. Record the exact commit SHA tested by each workflow.
2. Do not transfer a passing result from an older SHA to a newer commit.
3. A cancelled or queued workflow is not a pass.
4. A successful deploy is not proof that all clients or backend services compile.
5. A provider is operational only when its supported capabilities are exercised against a real or provider-approved sandbox endpoint.
6. A financial workflow is complete only after verified provider status and ledger reconciliation.
7. Mark a row COMPLETE only after its full dependency path and downstream consumers pass integration tests.
8. Update this register after each coherent implementation increment; keep unresolved gaps visible.

## Current completion verdict

**TOTAL REPOSITORY INTEGRATION: PARTIAL — NOT COMPLETE.**

The first implementation increment has addressed known Rust and frontend compile blockers from the previous CI evidence. New workflows have been triggered for the latest commits. Their results must be inspected before any build-fix claim is upgraded to verified.

The largest remaining integration work is canonical provider ingestion across all supported instruments, scanner-to-adaptive causal processing, live/backtest parity, broker-native execution conformance, multi-account dispatch/reconciliation, and complete financial settlement/accounting recovery.


## CI-driven regression remediation — 2026-12-23

The first fully inspected multi-workflow result for commit `60d82448a96f5f4b69f5ba10662d0e442cb2da86` was not green:

- `Qoin live workspace checks`: Rust Clippy failed; Rust tests were skipped after lint failure.
- `Qoin Rust workspace`: Clippy failed; tests were skipped.
- `Qoin engine checks` and `Broker integration verification`: 711 passed, 19 failed, 6 ignored.
- `Qoin production smoke verification`: web returned HTTP 200 and the configured API eventually returned HTTP 200, but production reported `live_execution_approved=true` and market-event ingestion was not ready because `QOIN_LEDGER_MAINTENANCE_TOKEN` was not configured.
- Retired-reference, vector-engine quality, Axum/Drogon MongoDB integration, container build and React Native checks passed on that SHA.

The failing test and lint evidence drove these direct-to-`master` corrections:

- `51584231` — reject raw control characters before trimming trading-session selections.
- `72241f1b` — use floating-point tolerance for realized-return regression evidence.
- `1dfa5442` — compare adaptive queue snapshots safely when a deliberately corrupt NaN sample is present.
- `931fa874` — fail closed when an adapter advertises no adaptive variables; update dynamic feature-dimension and Crypto Spot profile expectations.
- `d1cf3c5b` — align the Binance USD-M credential test with valid read-only market-data permission.
- `bfb08a0b` — remove retired Pepperstone and IC Markets bridge aliases from the provider catalogue.
- `f07379ee` — seed an owner-scoped testnet account mapping in Binance USD-M HTTP adapter tests; production owner checks remain enforced.
- `ebebfd56` — point production smoke verification at the canonical `https://qoin.co.ke` web domain.
- `f189ddde` — mark the adaptive evidence-readiness regression as an executable test.
- `368762ee`, `6b448bc9`, `22498f51`, `2dd8fc51`, `49dc513a`, `a42a778b` — resolve reported Rust Clippy findings through a named capability type, boolean simplification, declarative test configuration, assertion cleanup, catalogue-record grouping and inclusive horizon validation.
- `232044c1` — correct mock-registry assertions so static descriptors do not claim live conformance readiness.
- `6c35b57e` — make live execution release approval fail closed when deployment variables are absent; the production environment still requires explicit review of its configured values.
- `922f1235` — correct the adaptive backtest warm-up assertion so the first decision may report one observation while later decisions must report cumulative observations despite a one-window compatibility ring.

**Verification state:** these remediation commits are implemented but not yet verified by a completed CI run on the latest inspected master SHA. The production smoke run also identified an external deployment configuration blocker: the Render environment must keep the live release gate disabled until the product is approved, and must provide the required ledger maintenance token before market-event ingestion can be declared ready. No live order or money movement was performed.

The full repository remains **PARTIAL**. Provider execution conformance, scanner ingestion coverage, adaptive live/backtest parity, persistent live-session recovery, financial settlement reconciliation, and cross-client integration are not certified complete.


## Mobile credentials, dynamic Mechanics and Binance Spot replay — implementation batch

These changes were committed directly to `master` in `92a1018bc24930547dd43e258f262f2b24559603`:

- Native mobile credential flow: React Native Settings provides provider selection, descriptor-driven credential fields, environment selection, active connection status and disconnect controls. The native API endpoint authenticates the owner, enforces HTTPS in production, validates the descriptor and seals the payload into the existing RSA-OAEP/AES-GCM envelope before the shared provider-specific verification/persistence flow.
- Credential security: native envelope encryption has a round-trip regression test; credential payload fields are zeroized on drop; a separate development-only insecure transport override is disabled by default.
- Binance Spot historical backtesting: a provider-specific frontend adapter is added for the existing backend aggregate-trade stream and cash-spot simulator, and the provider is exposed for backtest selection without claiming live execution support.
- Dynamic Mechanics UI: feature names, feature-space labels, contribution rows and attention matrix dimensions are derived from the returned decision schema rather than a fixed seven-variable list.
- Broker directory: the navbar lists only supported user credential or session connection flows; unsupported scaffolds are no longer presented as connectable. Alpaca is included in the broker catalogue, and OANDA/Exness status notes reflect their actual read-only/account capabilities without granting live execution.
- Deployment consistency: Netlify deployment, live workspace checks, web environment examples and Render deployment documentation use `https://qoin-full-repo.onrender.com`; canonical web origin is `https://qoin.co.ke`.

**Status: IMPLEMENTED — NOT VERIFIED.** The exact-commit workflows for `92a1018` were cancelled by subsequent master commits. Current master has queued workflow runs; no relevant workflow is counted as passing until the final integration commit's jobs complete successfully.


## Owner-scoped global scanner credential correction — 2026-12-23

- `f61db253d0f3143cc0efd2a106289c4b03fd5a4b` — removed the global scanner's deployment-environment OANDA and Alpaca credential adapters. Those paths previously read `OANDA_ACCESS_TOKEN`, `OANDA_ACCOUNT_ID`, `ALPACA_API_KEY` and `ALPACA_API_SECRET`, which could cause a global worker to poll using deployment credentials rather than the connected user's selected account.
- The global supervisor now polls only public Binance Spot/USD-M/COIN-M feeds. OANDA, Alpaca and other credentialed providers are excluded from that global public-feed path and must be served through the existing owner/account-scoped credential and quote-refresh pipeline. No user broker credential is inferred from deployment environment variables.
- Added a regression test asserting that only the public Binance feeds are eligible for global polling and that OANDA, Alpaca, Exness, IG and cTrader are not.
- **Status: IMPLEMENTED — NOT VERIFIED.** Exact-commit GitHub Actions results must pass before upgrading this correction. The broader account-scoped adapter coverage and provider-native end-to-end ingestion remain PARTIAL.

- `8cd5623876d8f2acf3f463c22cfcf1ab0d5f26cb` — tightened global universe reconciliation so it materializes global child scanners only for the same supported public-feed providers. Credentialed brokers are no longer represented by idle global child workers; their scanner activity must come from owner/account-scoped ingestion. This keeps global scanner counts from implying provider coverage that the global worker cannot actually deliver.


## Persistent live-session restart recovery regression — 2026-12-23

- `19635bfb5a8ea05fa2c0840452f1ed38fb157788` — extracted the scanner's MongoDB lease-claim predicate into a single helper used by the production worker and added a regression test for restart recovery. The claim is owner- and generation-scoped, requires desired state `running`, execution enabled and live mode, and allows takeover only after the previous lease expires (or renewal by the same worker). An unexpired lease owned by another worker is not eligible for takeover.
- Existing startup wiring launches the trading-session status reconciler and scanner worker from the Axum service; the session's desired state is durable in MongoDB, not held by the mobile process.
- **Status: IMPLEMENTED — NOT VERIFIED.** This test validates the query contract, not a multi-process MongoDB crash/restart integration scenario. Full concurrent-user and process-restart integration evidence remains outstanding.


## Account-scoped market-data selection normalization — 2026-12-23

- `de9a5ebb9b7e5434d31ef4fdf561f67c889ce4ed` — normalized the owner UID at the durable market-data selection boundary before building owner/broker/account identities. Empty, oversized, and control-character-containing owner IDs are rejected. Added regression coverage for whitespace-normalized owner IDs, broker/account normalization, and newline-bearing owner-ID rejection. The normalized identity is then used by the existing account-scoped catalogue/quote worker, which revalidates broker-account eligibility and provider market-data authorization before provider I/O and sends accepted quotes to canonical engine ingestion.
- **Status: IMPLEMENTED — NOT VERIFIED.** Exact-commit GitHub Actions results are pending; provider-by-provider live adapter evidence remains separate.


## Provider-native public trade parsing and regression coverage — 2026-12-23

- `342027b9f738bc5552d80e487cd1d99e8a45218c` — extracted the Binance Spot/USD-M/COIN-M trade payload validation into a deterministic parser used by the live global scanner before canonical event submission. It validates provider eligibility, trade identity, price/size, side, timestamp bounds and maximum event age; malformed, stale, future-dated and credentialed-provider payloads are rejected. Added regression tests for valid buyer/maker side mapping and all rejection cases. This remains sandbox-free parsing coverage: no real provider order or account operation is performed.
- **Status: IMPLEMENTED — NOT VERIFIED.** Awaiting exact-commit GitHub Actions results.


## Concurrent live-session start serialization — 2026-12-23

- `bf641b040e93077b7d022dcbe7e92b4b6c885267` — changed the durable live-session start write to an atomic owner-scoped predicate that excludes an already-running session. The unique MongoDB owner index makes concurrent upserts mutually exclusive; a racing request that loses to an already-running session now returns HTTP 409 instead of receiving a second accepted start. Added a unit regression test for the atomic filter. A follow-up test-attribute correction is in `e152ca8a55e3bfdc075aaf2509f1be05f760512e`.
- **Status: IMPLEMENTED — NOT VERIFIED.** Requires exact-commit Rust and MongoDB integration CI; no multi-request race test against a live MongoDB replica set has yet been evidenced.


## Market-data purpose and credential-scoped catalogue hardening — committed to master

- `scanner_catalogue::active_broker_ids` intersects exact `(owner_uid, broker_id, account_id)` mappings with eligible account records and configured `market_data` purpose selections. A connected account without an explicit market-data purpose selection cannot activate scanner catalogue discovery.
- The shared `selected_market_data_account_refs` parser is reused by both the owner-scoped scanner worker and global catalogue eligibility. It rejects malformed owner/account identities and prevents cross-owner account selection.
- Public global catalogue discovery is restricted to unauthenticated Binance Spot, USD-M, COIN-M and options catalogues. Deployment-wide `ALPACA_API_KEY`, `ALPACA_API_SECRET`, `OANDA_ACCESS_TOKEN` and `OANDA_ACCOUNT_ID` are no longer used for catalogue discovery.
- Alpaca and OANDA catalogue/quote refresh remains in the owner/account-scoped provider worker, using that account's encrypted credentials. The global scanner worker is filtered to public Binance feeds only.
- Added a regression test proving that market-data provider activation requires an exact owner/account selection and cannot inherit another user's account or a different purpose selection.
- Commit: `5b748193ff3cd4f76f9275fa1ece68183e19d0cc` (global catalogue activation now intersects explicit market-data purpose selections with exact eligible owner/account records; the account-scoped quote worker uses encrypted per-account provider adapters).
- **Status: IMPLEMENTED — NOT VERIFIED.** GitHub returned no push workflow runs for this exact commit at inspection time. This does not certify full provider-native coverage or live execution.


## Latest scanner catalogue coordination — 2026-12-23

- Shared provider catalogue leases now have MongoDB-backed initialization, lease fencing, circuit-breaker transition coverage and atomic lease release. Commits: `5c2074023d`, `7679ac9002`, `c78f5610cb`, `3cc06c9943`, `162e258337`.
- These changes complement the market-data-purpose selection gate and public-feed-only global scanner. Their workflow runs are queued; they are not yet marked VERIFIED.

## Five-provider account UX and Binance Spot backtest ledger correction — staged

- Navbar broker connection choices are aligned to the five user-managed credential providers: Binance Spot, Binance USD-M, Exness, Alpaca and OANDA. IG's separate session-v3 path is not mixed into this five-provider credential catalogue.
- Broker funding and withdrawal messages use the canonical Qoin product name. This is a label correction only; provider-backed transfer submission and settlement reconciliation remain BLOCKED/NOT IMPLEMENTED for providers without verified rails.
- The backtest ledger now records the Binance Spot frontend adapter and CryptoSpot cash-replay path. Shared execution simulator item 4 remains unchecked because provider-handler-path regression tests and verified account-specific fee/margin assumptions are still outstanding.
- **Status: IMPLEMENTED — NOT VERIFIED** until the corresponding React web, Rust, broker integration and production smoke workflows pass on the final master commit.
