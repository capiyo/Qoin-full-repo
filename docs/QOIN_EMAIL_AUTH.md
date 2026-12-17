# Qoin email verification and sessions

Qoin owns authentication. The web and Expo clients call the Axum API through the Drogon gateway; Firebase Authentication, Firestore, Firebase Storage, and Firebase Cloud Messaging are not part of this sign-in flow.

## Sign-in flow

1. The client posts an email address to `POST /api/v1/auth/request-code`.
2. Axum normalizes the address, enforces a 60-second resend cooldown, generates a six-digit code, stores only an HMAC-SHA256 digest in MongoDB, and sends the code through Resend.
3. The code expires after 10 minutes. Five incorrect attempts invalidate that code.
4. The client posts the email and code to `POST /api/v1/auth/verify-code`.
5. Axum creates or loads the MongoDB `qoin_users` account and returns a signed HS256 session token.
6. The client uses that token as a Bearer token for authenticated Qoin API requests. Web stores it in local storage; Expo stores it with AsyncStorage.

Sessions expire after 30 days. Signing out clears the client-side token. Server-side token revocation is not implemented yet; stolen tokens remain valid until expiry.

## Required server configuration

Set these variables on the Axum service:

- `QOIN_AUTH_SECRET`: at least 32 characters of high-entropy secret material. Render generates this automatically in the Blueprint.
- `QOIN_RESEND_API_KEY`: a Resend API key.
- `QOIN_AUTH_EMAIL_FROM`: a sender identity on a domain verified in Resend, for example `Qoin <auth@your-domain.example>`.

The MongoDB URI and database settings remain the existing `QOIN_MONGODB_URI` and `QOIN_MONGODB_DATABASE`. The API creates the email-code collection and a TTL index for expired codes automatically.

For local development, copy the placeholders from `.env.example`, generate a secret with `openssl rand -hex 32`, and use a verified sender address from your Resend account. Do not commit real credentials.

## Client configuration

- Gateway: set `QOIN_CORS_ORIGINS` to a comma-separated exact allowlist of browser origins, for example `https://your-qoin-web-domain.example`. For local Vite development, allow `http://localhost:5173` and `http://127.0.0.1:5173`. Do not use `*` for production.

- Web: set `VITE_QOIN_API_URL` to the Drogon gateway base URL.
- Expo: set `EXPO_PUBLIC_QOIN_API_URL` to a gateway address reachable from the device, not `127.0.0.1` on a physical phone.

The same Qoin auth client is shared by web and Expo. Expo injects AsyncStorage into the shared client at startup.

## Current boundaries

- Archive symbols and broker selections are stored on the Qoin user document in MongoDB.
- Existing records keyed by legacy Firebase UIDs are not automatically linked to the new email-derived Qoin account IDs; migrate them explicitly if existing user data must be preserved.
- Profile image uploads are temporarily unavailable; the previous Firebase Storage dependency has been removed.
- Browser/device push delivery is disabled; notification history and preferences remain available in Qoin.
- Google OAuth is not included in this email-only implementation.
- Add IP-based throttling, server-side session revocation, and security monitoring before opening registration to high-volume public traffic.
