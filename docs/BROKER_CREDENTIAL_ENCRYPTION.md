> **Implementation status: design only.** The described sealed-box protocol, public-key endpoint, client helper, encrypted credential collections, and credential lifecycle routes are not present in the current Qoin code. Do not assume per-user broker credential onboarding or encrypted credential storage is available. Current broker connectors use operator-provisioned deployment secrets and account allowlists. This document is a proposed design, not a description of deployed functionality.

# Broker credential encryption

## Implemented Exness connection flow

- `GET /api/v1/broker-credentials/public-key` publishes the server's RSA public key.
- `POST /api/v1/broker-credentials/exness` requires a verified Funspot session and a browser-encrypted credential envelope.
- The browser generates a one-time AES-256-GCM key and 96-bit nonce, encrypts the Exness API key, private signing key, account number, Trader API Gateway origin and Payments API origin, then wraps the AES key with RSA-OAEP/SHA-256.
- The backend decrypts only to validate the Exness account and instruments. MongoDB stores the original encrypted envelope in `broker_connections`, keyed by Funspot owner, broker and account.
- Each account connection is owner-scoped. A user may connect multiple Exness platform accounts; both sides of an internal transfer must be linked to the same Funspot owner.
- `POST /api/v1/broker-credentials/exness/disconnect` revokes the user's Exness connections and disables the mapped accounts.
- Exness MT4/MT5 accounts are not supported by this Payments API transfer connector.

### Required backend secret

Generate a 3072-bit RSA private key in a secure environment:

```sh
openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:3072 -out broker-credential-private.pem
```

Configure the full PKCS#8 PEM value as `QOIN_CREDENTIAL_SEAL_PRIVATE_KEY_PEM` in the backend deployment secret manager. Do not put it in the repository, frontend environment, MongoDB, email or chat. The backend derives the public key from this private key. Use a different keypair for each environment and plan an explicit re-encryption migration before rotating it; existing envelopes cannot be decrypted after replacing the private key.

The Exness user must supply the API key identifier, Ed25519 private signing key, exact account number, assigned Trader API Gateway origin, and assigned Payments API origin. The API key must have the Exness scopes required for account/instrument access and internal transfers. Funspot does not receive the broker password and does not use the Funspot email/password to authenticate with Exness.


Qoin uses one credential-transport and storage encryption protocol: **libsodium sealed boxes** (crypto_box_seal / crypto_box_seal_open, X25519 + XSalsa20-Poly1305).

## Flow

1. The backend loads one matching 32-byte public/private keypair from its secret manager.
2. GET /api/v1/broker-credentials/public-key returns only the public key and protocol version.
3. Web and React Native clients use the shared @qoin/core createQoinBrokerConnection function. It fetches the public key, seals the JSON credential object in the client, and sends only sealed_credentials_hex over HTTPS.
4. Axum stores the opaque sealed ciphertext. It never receives plaintext credentials on the create-connection route.
5. A new credential record starts in `pending_validation`. The owner-scoped `load_owned_credentials` helper checks both the credential and its connection; it decrypts only when the connection is `active`, `validation_status=validated`, and `executable=true`. Decrypted values remain server-side and must never be logged or returned to a client.

Sealed boxes are anonymous encryption, not sender authentication. Qoin email-verified session verification and owner-scoped database queries remain mandatory for all connection writes and reads. HTTPS is also mandatory; sealed boxes do not replace transport security.

## Generate the backend keypair

Run from frontend/packages/core after installing workspace dependencies:

```sh
node --input-type=module -e 'import sodium from "libsodium-wrappers"; await sodium.ready; const pair = sodium.crypto_box_keypair(); console.log("QOIN_CREDENTIAL_SEAL_PUBLIC_KEY_HEX=" + sodium.to_hex(pair.publicKey)); console.log("QOIN_CREDENTIAL_SEAL_SECRET_KEY_HEX=" + sodium.to_hex(pair.privateKey));'
```

Store both values in the backend secret manager. The private key must never be put in frontend environment variables, source control, MongoDB, build artifacts, or client responses. The public key may be served by the backend endpoint.

Both variables must be non-empty when enabling broker credential encryption. If both are unset or blank (as in the example environment and CI smoke test), encryption remains disabled and the credential-public-key / connection-create routes fail closed with HTTP 503. If only one key is supplied, or either supplied key is malformed, Axum rejects startup. A complete 32-byte public/private keypair is required to enable the feature. The current backend loads one active keypair. Before replacing it, re-encrypt every stored credential with the new public key while the old private key is still available; do not rotate the environment variables until the migration is complete. Ciphertext encrypted to an old public key cannot be opened with a newly rotated private key.

## Request contract

```json
{
  "broker_id": "oanda",
  "display_name": "Primary OANDA",
  "auth_method": "api_key",
  "sealed_credentials_hex": "<libsodium crypto_box_seal ciphertext encoded as hex>"
}
```

MongoDB stores ciphertext_hex, encryption_algorithm=libsodium_crypto_box_seal, and encryption_version=1. It does not store a nonce field because the sealed-box format embeds the ephemeral public key and derives its nonce.

## Operational notes

- Legacy AES-GCM credential records from earlier development builds are not readable by the sealed-box implementation. If any such records exist, users must reconnect and re-enter those broker credentials before switching to this version; do not silently treat legacy ciphertext as a valid sealed box.

- Use a distinct keypair per environment.
- Rotate by versioning the key and re-encrypting existing records before retiring the old private key.
- Never log request bodies, credential JSON, ciphertext payloads, or decrypted values.
- Do not treat a successful decrypt as broker authentication; each adapter must validate credentials with the provider API before the connection can be marked connected.

## Validation and revocation gates

- Connection creation stores ciphertext as `pending_validation`; it does not imply that a provider accepted the credentials or that an account was discovered.
- The generic credential loader refuses pending, disconnected, revoked, unvalidated, or non-executable connections. A future provider-validation workflow must use a narrowly scoped validation path and only activate the connection after authenticated provider checks and account mapping succeed.
- Disconnect first marks the connection revoked and non-executable, then marks the credential record revoked before attempting ciphertext deletion, and finally disables linked account records. A cleanup failure returns HTTP 503 with operator-attention context; the connection remains revoked.
- No provider validation flow is currently wired. New connections therefore remain pending validation and cannot be used for order submission.
