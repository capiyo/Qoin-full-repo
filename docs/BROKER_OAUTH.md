# Broker-neutral OAuth configuration

OAuth is an optional provider capability, not a broker default. Qoin's verified user identity owns each grant; provider credentials are never derived from Google credentials or from an email address.

## Runtime secrets

Configure these secrets on the Axum service:

- `QOIN_BROKER_OAUTH_TOKEN_KEY`: base64url (no padding) or standard base64 encoding of exactly 32 random bytes. Used for AES-256-GCM encryption of OAuth access/refresh tokens at rest in MongoDB. Rotate only with a migration that decrypts and re-encrypts every stored grant.
- `QOIN_BROKER_OAUTH_PROVIDERS`: JSON object keyed by stable broker ID. Do not commit production client secrets.
- `QOIN_BROKER_OAUTH_RETURN_URL`: fixed HTTPS app route to receive the successful callback result. The callback never accepts a browser-supplied redirect URL.

Example shape (placeholders only):

```json
{
  "provider_id": {
    "authorization_url": "https://provider.example/oauth/authorize",
    "token_url": "https://provider.example/oauth/token",
    "client_id": "deployment-client-id",
    "client_secret": "deployment-client-secret",
    "redirect_uri": "https://api.example.com/api/v1/broker-oauth/callback",
    "scopes": ["account:read", "trading:read"],
    "client_auth": "basic",
    "revocation_url": "https://provider.example/oauth/revoke",
    "accounts_url": "https://provider.example/api/accounts",
    "accounts_path": "/accounts",
    "account_id_path": "/id",
    "account_name_path": "/name"
  }
}
```

Only HTTPS endpoints are accepted. The authorization-code flow uses state and a ten-minute one-time state record. PKCE S256 is enabled by default and may be disabled only for providers whose official flow does not support it. The callback exchanges the code server-side using provider-configured HTTP method, client-auth mode and token response field names and stores encrypted tokens under the authenticated Qoin owner UID and provider ID. It redirects only to the fixed `QOIN_BROKER_OAUTH_RETURN_URL` and adds a non-secret completion status; the browser never receives tokens.

## cTrader Open API provider configuration

cTrader does not use the generic form-POST token exchange or REST account-list endpoint. Its official flow uses an authorization URL, a GET request to `https://openapi.ctrader.com/apps/token`, and account discovery over the cTrader JSON WebSocket API on port 5036. The vault supports provider-specific token request/response mappings:

```json
{
  "ctrader": {
    "authorization_url": "https://id.ctrader.com/my/settings/openapi/grantingaccess/",
    "token_url": "https://openapi.ctrader.com/apps/token",
    "client_id": "<deployment-secret>",
    "client_secret": "<deployment-secret>",
    "redirect_uri": "https://<api-host>/api/v1/broker-oauth/callback",
    "scopes": ["trading"],
    "client_auth": "query",
    "token_method": "get",
    "pkce": false,
    "authorization_params": {"product": "web"},
    "access_token_field": "accessToken",
    "refresh_token_field": "refreshToken",
    "expires_in_field": "expiresIn",
    "ctrader_environment": "live"
  }
}
```

For the managed cTrader configuration, the backend can also build this provider entry from deployment secrets instead of requiring the full JSON object: set `QOIN_CTRADER_CLIENT_ID`, `QOIN_CTRADER_CLIENT_SECRET`, `QOIN_CTRADER_REDIRECT_URI` and optionally `QOIN_CTRADER_ENVIRONMENT` (`live` or `demo`). The redirect URI must exactly match the URI registered in the cTrader Open API application and the API callback route. These are Qoin application credentials and belong only in the Axum service's secret configuration; end users authorize their cTrader ID in the official consent screen. `brokerTitleShort` returned by cTrader is retained as the linked account's broker label, so Pepperstone and IC Markets accounts can be identified under the shared cTrader connector. The current deployment setting selects one cTrader environment per connector; configure the desired environment explicitly. Set `ctrader_environment` to `demo` for demo accounts. cTrader account discovery and selected-account authorization use its official JSON WebSocket messages (application auth 2100/2101, account list 2149/2150, account auth 2102/2103); it does not use a REST account endpoint. Account authorization also requires the provider permission scope to be `SCOPE_TRADE` and enforces the configured live/demo host. The cTrader OAuth exchange and account discovery are implemented, but cTrader execution, account snapshots, symbol metadata, pricing, margin, native protection and reconciliation are still not implemented and remain fail-closed. No provider-side revocation endpoint is configured; disconnect removes the local grant without claiming to revoke consent at Spotware.

## IG session-v3

IG's documented flow is not an authorization-code redirect. The user supplies their IG API key, username and password to the authenticated Qoin connection form. The backend sends them once to the official `POST /session` Version 3 endpoint over HTTPS, then encrypts the returned OAuth access/refresh tokens together with the API key and fixed live/demo API base URL. The password is not stored. Refresh uses IG's `POST /session/refresh-token` endpoint; disconnect calls `DELETE /session` before clearing the local grant.

- Live API base: `https://api.ig.com/gateway/deal`
- Demo API base: `https://demo-api.ig.com/gateway/deal`
- Session creation: `POST /session`, header `Version: 3`, `X-IG-API-KEY`, JSON `identifier` and `password`.
- Token refresh: `POST /session/refresh-token`, header `Version: 1`, `X-IG-API-KEY`, JSON `refresh_token`.
- Account discovery: `GET /accounts`, header `Version: 1`, `X-IG-API-KEY`, and `Authorization: Bearer <access_token>`.

IG session-v3 setup is available at `POST /api/v1/broker-oauth/ig/session`. The returned account list is persisted owner-scoped with `status=pending_verification` and `trading_enabled=false`. The registered IG adapter consumes the shared vault and verifies that the selected account is returned by IG and linked to the same Qoin owner. IG trading methods remain fail-closed until market metadata, account snapshots, pricing, margin, native protection and reconciliation are implemented and tested. API keys and passwords must never be committed to the repository or supplied as deployment-wide shared user credentials.

## API

- `GET /api/v1/broker-oauth/start?broker_id=...` — authenticated; returns the provider authorization URL.
- `GET /api/v1/broker-oauth/callback?code=...&state=...` — provider redirect; state is one-use and owner-bound.
- `GET /api/v1/broker-oauth/connections` — authenticated, token-free list.
- `GET /api/v1/broker-oauth/accounts?broker_id=...` — authenticated; calls the configured provider account endpoint with the server-held access token and maps account IDs/names using provider-specific JSON pointers, or the cTrader JSON WebSocket account-list flow and persists owner-scoped account mappings. Newly discovered accounts are deliberately `pending_verification` with `trading_enabled=false`; OAuth consent alone never authorizes execution.
- `POST /api/v1/broker-oauth/revoke?broker_id=...` — authenticated; calls the provider revocation endpoint when configured, then removes the local encrypted grant. The response distinguishes provider revocation success, failure, and unsupported.

The generic provider registry is for providers with an official authorization-code flow and approved scopes. cTrader is configured there with its documented non-PKCE GET token exchange and JSON WebSocket account discovery. IG is handled by its separate official session-v3 flow because it requires the user's IG API key and login credentials. Providers that expose only API keys must use a provider-native credential adapter; providers without a completed native adapter remain unsupported catalogue entries. Do not invent OAuth endpoints or pass Google credentials to a broker.

## Integration boundary and limitations

OAuth grants are not automatically execution credentials. The registered IG and cTrader adapters consume the shared `BrokerAdapter::oauth_access_token` contract and verify owner-scoped account authorization. Their execution methods remain fail-closed pending full instrument, account snapshot, pricing, margin, native protection and reconciliation conformance. Exness signed API authentication remains separate. Unsupported catalogue entries have no execution route. IG disconnect calls its documented session logout endpoint; cTrader local disconnect clears Qoin's grant because no provider revocation endpoint is configured. Other providers use remote revocation only when their official endpoint is configured. No OAuth grant enables live order dispatch by itself.
