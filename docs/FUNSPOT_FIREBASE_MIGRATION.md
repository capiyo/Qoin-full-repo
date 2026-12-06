# Funspot Firebase identity migration

This branch starts the Qoin-to-Funspot client migration by reusing the Firebase project and native registrations already used by Future.

## Shared native identity

- Firebase project: `funzy-d56d7`
- Android application ID: `com.tech.Funzy`
- iOS bundle identifier: `com.futa.clasha`
- Firebase Authentication provider: Google
- Firebase Storage and Cloud Messaging are intended to use the same project after their rules and backend registration paths are reviewed.

The Android package is intentionally identical to Future's package. Android treats the two builds as the same application identity: they cannot be installed side-by-side, and installing one updates/replaces the other. This is acceptable for the current development phase and can be separated later by creating a new Firebase Android app registration and changing the package ID.

## Client environment

Mobile environment values (never put service-account credentials here):

```dotenv
EXPO_PUBLIC_FIREBASE_API_KEY=<Firebase Android client API key>
EXPO_PUBLIC_FIREBASE_AUTH_DOMAIN=funzy-d56d7.firebaseapp.com
EXPO_PUBLIC_FIREBASE_PROJECT_ID=funzy-d56d7
EXPO_PUBLIC_FIREBASE_STORAGE_BUCKET=funzy-d56d7.firebasestorage.app
EXPO_PUBLIC_FIREBASE_MESSAGING_SENDER_ID=661929781606
EXPO_PUBLIC_FIREBASE_APP_ID=1:661929781606:android:56a13272d99e6865f780a7
EXPO_PUBLIC_GOOGLE_ANDROID_CLIENT_ID=661929781606-c3lj4r1ufg1350tdd8vsdlemois1j1cb.apps.googleusercontent.com
EXPO_PUBLIC_GOOGLE_WEB_CLIENT_ID=<Google Cloud OAuth Web client ID>
EXPO_PUBLIC_GOOGLE_IOS_CLIENT_ID=<Google Cloud OAuth iOS client ID>
```

Google provider must be enabled in Firebase Authentication. The Android OAuth client is tied to the existing package and signing certificate; verify the actual development/release keystore fingerprint against Firebase before testing native sign-in. Web and iOS OAuth client IDs must come from Google Cloud Console and are not guessed.

## Current implementation boundary

The mobile Expo configuration now uses the shared Android package and Firebase client project. The mobile app has a Firebase JS SDK client with AsyncStorage-backed auth persistence and a Google ID-token sign-in screen.

**The backend migration is not complete.** Qoin's current `qoin_auth.rs` issues and verifies Qoin-owned HS256 email-code sessions. Its `/auth/me` endpoint does not verify Firebase ID tokens. Do not send Firebase ID tokens to the existing Qoin API session verifier, and do not remove the legacy backend verifier until a Firebase verifier has been implemented and tested.

Remaining required backend work:
1. Add Firebase Secure Token JWKS verification (RS256; key rotation/cache; issuer, project audience, expiry, subject/UID checks).
2. Resolve the verified Firebase UID to an owner-scoped MongoDB `qoin_users` record, using `firebase_project_id + firebase_uid` as the stable identity key; never key solely on email.
3. Replace or version `/auth/me` and protected-route authentication so Firebase tokens are accepted and legacy email-code sessions are explicitly deprecated without silently accepting both.
4. Preserve existing Archive, profile, preferences and trading data by linking legacy Qoin user records through an explicit, audited migration. Do not automatically merge accounts by matching email.
5. Add backend tests for invalid signature, wrong project/audience, wrong issuer, expired token, UID mismatch, unknown signing key, JWKS refresh, disabled/missing Firebase configuration and owner isolation.
6. Only after backend verification is deployed and tested, change the shared API client to attach refreshed Firebase ID tokens.

## Storage and notifications

Client Firebase Storage initialization is present, but Storage rules have not been copied or deployed by this change. Before enabling uploads, add UID-scoped rules and test profile/workspace path access. FCM registration and backend HTTP v1 sending are also not yet ported. Keep service-account JSON/private keys in deployment secret storage only; never in app configuration or Git.

## Separation

Do not import Future's MongoDB, agent/workspace backend, service-account secrets, or application-specific business logic. Qoin's MongoDB remains authoritative for Qoin profiles, Archive persistence, trading and research data. Only Firebase project identity and explicitly reviewed client Firebase services are shared.
