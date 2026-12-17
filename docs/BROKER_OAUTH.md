# Broker-neutral OAuth configuration

OAuth is an optional provider capability, not a broker default. Funspot's verified user identity owns each grant; provider credentials are never derived from Google credentials or from an email address.

## Runtime secrets

Configure these secrets on the Axum service:

- `QOIN_BROKER_OAUTH_TOKEN_KEY`: base64url (no padding) or standard base64 encoding of exactly 32 random bytes. Used for AES-256-GCM encryption of OAuth access/refresh tokens at rest in MongoDB. Rotate only with a migration that decrypts and re-encrypts every stored grant.
- `QOIN_BROKER_OAUTH_PROVIDERS`: JSON object keyed by stable broker ID. Do not commit production client secrets.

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
    "client_auth": "basic"
  }
}
```

Only HTTPS endpoints are accepted. The authorization-code flow uses state, a ten-minute one-time state record, and PKCE S256. The callback exchanges the code server-side and stores encrypted tokens under the authenticated Funspot owner UID and provider ID. The browser receives only connection metadata.

## API

- `GET /api/v1/broker-oauth/start?broker_id=...` — authenticated; returns the provider authorization URL.
- `GET /api/v1/broker-oauth/callback?code=...&state=...` — provider redirect; state is one-use and owner-bound.
- `GET /api/v1/broker-oauth/connections` — authenticated, token-free list.
- `POST /api/v1/broker-oauth/revoke?broker_id=...` — authenticated local revocation and token deletion.

The provider registry must contain only providers with an official OAuth authorization-code flow and approved scopes. Providers that expose API keys or MT4/MT5 bridges must use their own documented credential/bridge adapter instead; do not invent OAuth endpoints or pass Google credentials to a broker.

## Integration boundary and limitations

OAuth grants are not yet broker execution credentials automatically. Each provider adapter must explicitly load/decrypt its own grant, refresh it when supported, map the authorized account(s), and pass provider-specific sandbox/conformance checks before it can be used for trading. Local revocation currently removes Funspot's stored grant; provider-side revocation endpoints are not yet configured. No OAuth grant enables live order dispatch by itself.
