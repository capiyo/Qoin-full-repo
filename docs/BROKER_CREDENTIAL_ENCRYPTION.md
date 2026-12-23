# Broker credential encryption

 > **Implementation status:** Exness and OANDA use the encrypted per-user credential envelope. IG uses its dedicated session-v3 OAuth-token vault. Pepperstone and IC Markets use the shared cTrader Open API OAuth connector. Deployment and CI verification are still required before calling these flows production-ready.

## Implemented protocol

Qoin uses browser-side hybrid encryption for the Exness connection:

1. The client requests `GET /api/v1/broker-credentials/public-key`.
2. The browser generates a one-time AES-256-GCM key and 96-bit nonce.
3. It encrypts the Exness credential payload with AES-256-GCM.
4. It wraps the AES key with the backend RSA public key using RSA-OAEP/SHA-256.
5. It sends only the encrypted envelope to `POST /api/v1/broker-credentials/exness` over HTTPS.
6. The backend decrypts the envelope in memory, validates account access and instrument discovery with Exness, then stores the original encrypted envelope in MongoDB. The plaintext is not stored or returned.
7. Each record is scoped to the authenticated Qoin owner, Exness account number and broker. Multiple Exness platform accounts can be connected separately.

The credential payload contains the API key identifier, Ed25519 private signing key, Exness platform account number, assigned Trader API Gateway origin and assigned Payments API origin. It does not contain the user's Exness website password or Qoin password.

## Backend secret configuration

Generate a 3072-bit RSA private key in a secure environment:

```sh
openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:3072 -out broker-credential-private.pem
```

Configure the full PKCS#8 PEM value as `QOIN_CREDENTIAL_SEAL_PRIVATE_KEY_PEM` in the Axum deployment secret manager.

- Never commit the private key or place it in frontend environment variables, MongoDB, build artifacts, email or chat.
- Use a different keypair per environment.
- The public key is derived from the private key and served by the backend.
- Replacing the private key makes existing encrypted envelopes unreadable. Key rotation requires decrypting and re-encrypting every active envelope before retiring the old key.
- If this variable is missing, the public-key endpoint returns 503 and the connection flow remains unavailable.

## API routes

- `GET /api/v1/broker-credentials/public-key` — returns public key and protocol version.
- `POST /api/v1/broker-credentials/exness` — authenticated encrypted credential submission and provider validation.
- `POST /api/v1/broker-credentials/exness/disconnect` — authenticated revocation and account trading disablement.

The live Exness API client loads the encrypted record only for the matching signed-in owner and account, decrypts it server-side, and constructs the provider client in memory. Exness account records cannot be reassigned to a different Qoin owner through this route.

## Exness prerequisites and limitations

- The user must create an Exness API key and Ed25519 signing key through Exness Key Management.
- The API key must grant account and instrument read access; internal transfers additionally require the Exness `Internal transfers` scope.
- Use the exact HTTPS Trader API Gateway and Payments API origins assigned by Exness. Qoin validates HTTPS origins and does not guess provider hosts.
- This connector supports eligible Exness API accounts only. Other account platforms are outside this connector's supported scope and cannot be used with its internal-transfer route.
- Internal transfers are Exness-to-Exness account movements. They do not move funds directly from the Qoin M-Pesa wallet into Exness.
- A successful credential validation does not authorize live orders. Funding reconciliation, risk checks, operator approval and the execution kill switch remain independent gates.

## Security requirements

- Never log credential request bodies, decrypted credentials, signing keys or encrypted envelopes.
- Do not put credentials in query parameters, browser local storage, analytics or error telemetry.
- HTTPS is mandatory.
- Credential connection creation and revocation require a verified Qoin session.
- A successful decrypt is not proof of provider authentication; credentials are marked active only after Exness account details and instrument discovery succeed.
- Disconnect revokes the credential connection and disables its linked broker account records.

## Other supported credential entry points

- **OANDA:** the user supplies their personal API token and chooses Practice or Live. The backend calls the official `GET /v3/accounts` endpoint using the Bearer token, discovers every account authorized by that token, and stores the original browser-sealed envelope per account in MongoDB. Practice is normalized to Qoin's `demo` account type. The token is treated as a password and never returned to the browser.
- **IG:** the user supplies their IG username, password and API key through the dedicated session-v3 form. The backend authenticates against the selected official Demo or Live API host, discovers accounts, and stores the encrypted OAuth access/refresh grant. The password is not persisted. Use `POST /api/v1/broker-oauth/ig/session`.
- **Pepperstone and IC Markets:** these are connected through cTrader Open API. Qoin's cTrader application client ID/secret are deployment-owned secrets (`QOIN_CTRADER_CLIENT_ID`, `QOIN_CTRADER_CLIENT_SECRET`); the end user authorizes their cTrader ID through the official consent screen. Configure `QOIN_CTRADER_REDIRECT_URI` to the registered HTTPS callback and optionally `QOIN_CTRADER_ENVIRONMENT` to `live` or `demo`. cTrader's `brokerTitleShort` is retained on discovered accounts to distinguish the broker. Do not ask users for cTrader application secrets.

All newly linked OANDA accounts remain unverified and trading-disabled until the native account verification and broker-adapter gates pass. OAuth consent or successful credential validation alone never enables live orders.


## Native mobile credential entry

React Native runtimes may not provide the browser WebCrypto RSA-OAEP/AES-GCM APIs used by the web form. Mobile clients therefore use the authenticated `POST /api/v1/broker-credentials/:broker_id/native` endpoint.

- The native endpoint accepts credentials only over HTTPS in production. The trusted Render reverse proxy must set `X-Forwarded-Proto: https`. In debug builds, insecure local testing is opt-in through `QOIN_ALLOW_INSECURE_NATIVE_CREDENTIALS=true`; it is disabled by default.
- The endpoint authenticates the Qoin owner, validates the provider descriptor and required fields, then immediately seals the in-memory payload with the same RSA-OAEP-256 + AES-256-GCM envelope format.
- The existing provider-specific verification and persistence path is reused. MongoDB receives only the sealed envelope; no plaintext credential field is persisted.
- Native request secrets are held only for the request lifetime and the credential payload's drop handler zeroizes its fields. Request bodies and credential values must never be logged.
- This native transport does not grant account permissions. Provider verification, market-data access, trading permission, purpose selection and live release gates remain independent.
