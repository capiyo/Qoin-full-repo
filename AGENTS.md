# Repository Engineering Instructions

## Mandatory branch policy

- `master` is the sole working and integration branch for all future Qoin development.
- Before making any change, check out or target the existing `master` branch.
- Commit every implementation, fix, test, documentation update, and integration change directly to `master`.
- Do not create feature, task, fix, staging, or temporary branches.
- Do not open pull requests for routine repository development; work directly on `master`.
- Do not push implementation commits to `main` or any other branch.
- If a tool or workflow cannot write directly to `master`, stop and report the exact blocker rather than silently creating another branch or using a different target.
- Preserve existing work. Inspect the current tree and history before editing; never overwrite or discard unrelated changes.
- Complete work sequentially: implement, run relevant tests/builds, fix failures, and continue to the next incomplete production-critical area. Do not replace implementation with a backlog or claim completion without evidence.

## Mandatory real-money product rule

- Full-money live automated trading is a required Funspot product capability across supported markets and providers. It must be implemented as an enableable production path and must never be made permanently disabled or paper-only.
- Do not confuse this product requirement with permission to bypass readiness controls. Production order dispatch remains fail-closed by default and may be enabled only for the exact authenticated user, broker account, instrument and operation after all required release gates pass.
- The user must explicitly opt into live trading and authorize the broker account. Never silently convert paper sessions to live or treat a scanner/model signal as authorization.
- Once explicit live authorization and configured risk policy are in place, do not require manual approval for every individual model decision/order.
- Verify cleared Qoin-wallet funding and the reconciled destination broker balance before enabling new-money order entry. A wallet debit or payment-provider acknowledgement alone is not proof of broker funding.
- Every enabled adapter must enforce account ownership, provider permissions, fresh account/instrument/quote/margin data, native protective-order semantics, durable idempotency, authoritative reconciliation, position management, audit trails and kill-switch controls.
- Never use real broker money in tests. Use mocks, deterministic fixtures and broker sandboxes for all automated validation.
- A provider catalogue entry, generic bridge registration, environment variable or mock adapter is not proof of execution readiness. Never claim a provider/account route is production-ready without provider-specific conformance evidence.
- Do not implement fake endpoints, guessed provider APIs, simulated receipts represented as broker acknowledgements, or unsupported operations mapped to different operations.

## Architecture and safety boundaries

- Rust/Axum remains the authoritative vector engine and decision/risk/state layer.
- C++/Drogon remains the HTTP/WebSocket gateway; it must not duplicate authoritative engine decisions.
- MongoDB remains the backend persistence layer.
- Web and React Native clients share the established `@qoin/core` contracts where applicable.
- Qoin authentication and user data must remain Qoin-owned. Never depend on Funspot authentication, backend services, or data.
- Broker credentials remain server-side and must never be accepted from or exposed to frontend clients.

## Verification and reporting

- Run the narrowest relevant tests during implementation and the applicable full validation suite before declaring a subsystem complete.
- Report the exact commit SHA, files changed, commands/checks run, and any checks that could not be run.
- Distinguish implemented, tested, configured, and deployed states. Never claim deployment or external service configuration without direct evidence.
