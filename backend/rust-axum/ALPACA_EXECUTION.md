# Alpaca execution adapter

Updated: 2026-12-19  
Provider ID: `alpaca`  
Asset scope: US equities

## Credentials and environment

The generic provider credential catalogue requests the Alpaca API key, secret, account ID and one of the official `paper` or `live` environments. The authenticated generic credential route reads `/v2/account` using the exact submitted key pair and selected host, checks the returned account ID, active status and trading permissions, then stores only the encrypted credential envelope and owner-scoped account mapping. The runtime adapter re-loads that owner's envelope for every operation and verifies the stored environment before signing. Paper and live endpoints are not interchangeable and the account mapping must match the selected environment.

## Implemented order scope

- Long-only market entry with an Alpaca OTO attached stop-loss.
- Full and volume-limited partial closes of long positions.
- Protective stop amendment and order cancellation.
- Account, position, open-order and asset snapshots.
- Latest quote retrieval through the configured Alpaca stock data feed.
- Deterministic client order IDs for entries and a durable MongoDB idempotency journal for entry, close and amendment operations.
- Order lookup by provider order ID or client order ID.
- Fill activity pagination, per-fill execution IDs, cumulative fill quantities and event timestamps.
- Realized PnL for Qoin-managed long closes from the position average entry price journaled before dispatch.

Short entries and short-position management are unsupported. External sell fills without a Qoin-managed cost-basis journal cause daily realized-PnL risk snapshot validation to fail closed. Fill activity pagination has a hard page bound; an incomplete history blocks dispatch and reconciliation. The adapter does not claim an authoritative commission schedule; provider fee fields are recorded when present.

## Release status

The adapter is registered and its provider descriptor is `live=true/live_ready=true` for the supported long-only scope. Mock-server tests cover authenticated account requests and order lookup; source-level tests cover OTO stop payload, long-only position validation and realized cost-basis arithmetic. The adapter fails closed for external sell fills without Qoin cost-basis metadata, unsupported short positions, missing account risk fields and activity-history pagination overflow. Paper accounts are included in scanner scope. Live-money execution remains subject to operator approval, owner/global kill switches, funding confirmation and all risk gates.

## Research limitation

A working Alpaca adapter, paper fill or historical backtest does not establish profitability. No CI, test, scheduled job or automated workflow may submit a real-money order.
