# Qoin Forex routing V1

## Quote discovery

The authenticated endpoint `GET /internal/forex/route-preview?symbol=EURUSD` inspects the signed-in user's active, trading-enabled live broker accounts. It asks each registered adapter for the provider's instrument specification and latest quote for the normalized key `FX:EURUSD`.

Only healthy, trading-enabled accounts whose adapter advertises market orders and native protective orders are considered. Instruments must be explicitly classified as Forex with matching base/quote currencies and a valid instrument specification. Quotes must have valid bid/ask identity and be no older than five seconds. Candidates are ordered by quoted spread in basis points, then quote age.

The endpoint returns the candidate routes, the lowest-spread fresh quote, and counts of checked/unavailable accounts. It does not expose credentials, place orders, reserve margin, or imply an account is execution-ready.

## Execution boundary

The route preview is market-data discovery only. Live order submission remains on the existing authenticated `POST /internal/orders` pipeline, which separately requires the configured execution token and release approval, a verified Qoin identity, cleared Qoin wallet eligibility, the trading kill switch, an owned active broker account, server-side credentials, an adapter, fresh account/instrument/quote data, native margin, protective-stop support and the portfolio risk gate. Ambiguous submissions require reconciliation; they are never blindly retried.

A broker directory entry or a quote candidate is not proof of execution capability. Multi-account fan-out continues to use the existing all-or-nothing aggregate-risk and durable parent/child lifecycle.

## V1 limitations

Spread ranking is a transparent first-pass route preview, not a complete smart-order router. It does not yet optimize commissions, market depth, slippage, swap/financing, market impact, latency or venue-specific execution probability. Add those only from fresh, attributable provider data; never synthesize missing costs or quotes.
