# Broker-neutral OAuth configuration

OAuth is an optional provider capability, not a broker default. Funspot's verified user identity owns each grant; provider credentials are never derived from Google credentials or from an email address.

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

Only HTTPS endpoints are accepted. The authorization-code flow uses state, a ten-minute one-time state record, and PKCE S256. The callback exchanges the code server-side and stores encrypted tokens under the authenticated Funspot owner UID and provider ID. It redirects only to the fixed `QOIN_BROKER_OAUTH_RETURN_URL` and adds a non-secret completion status; the browser never receives tokens.

## API

- `GET /api/v1/broker-oauth/start?broker_id=...` — authenticated; returns the provider authorization URL.
- `GET /api/v1/broker-oauth/callback?code=...&state=...` — provider redirect; state is one-use and owner-bound.
- `GET /api/v1/broker-oauth/connections` — authenticated, token-free list.
- `GET /api/v1/broker-oauth/accounts?broker_id=...` — authenticated; calls the configured provider account endpoint with the server-held access token and maps account IDs/names using provider-specific JSON pointers and persists owner-scoped account mappings. Newly discovered accounts are deliberately `pending_verification` with `trading_enabled=false`; OAuth consent alone never authorizes execution.
- `POST /api/v1/broker-oauth/revoke?broker_id=...` — authenticated; calls the provider revocation endpoint when configured, then removes the local encrypted grant. The response distinguishes provider revocation success, failure, and unsupported.

The provider registry must contain only providers with an official OAuth authorization-code flow and approved scopes. Providers that expose API keys or MT4/MT5 bridges must use their own documented credential/bridge adapter instead; do not invent OAuth endpoints or pass Google credentials to a broker.

## Integration boundary and limitations

OAuth grants are not yet broker execution credentials automatically. Provider adapters obtain tokens through the shared `BrokerAdapter::oauth_access_token` contract, which loads and refreshes the owner/provider grant from the encrypted vault. Each OAuth-capable provider adapter must call this method for its authenticated requests, map authorized account IDs to its own API session, and pass provider-specific sandbox/conformance checks before it can be used for trading. Existing API-key and MT5 adapters must not be switched to OAuth unless their official provider API supports it. Local revocation currently removes Funspot's stored grant; provider-side revocation endpoints are not yet configured. No OAuth grant enables live order dispatch by itself.
