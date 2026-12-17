# Funspot Firebase identity migration

This document describes Funspot authentication on `master`. Users can sign in with an email verification code or Google through the Firebase project shared with Future. Firebase is used only for Google identity and client services; Funspot's own MongoDB remains authoritative for profiles, Archive, payments, research, trading preferences and account-owned data.

## Shared native identity

- Firebase project: `funzy-d56d7`
- Android application ID: `com.tech.Funzy`
- iOS bundle identifier: `com.futa.clasha`
- Sign-in provider: Google through Firebase Authentication

The Android package is intentionally identical to Future's package for this development phase. Android cannot install both apps side-by-side; installing one updates/replaces the other. Separate registrations and package IDs can be introduced later.

## Implemented on master

- Expo app identity renamed to Funspot and Android package set to `com.tech.Funzy`.
- Native Firebase Auth initializes with AsyncStorage persistence in `firebase.native.ts`; the generic Firebase entry uses the platform default. Both register the shared auth adapter.
- Mobile startup imports the Firebase adapter before subscribing to shared Qoin auth, so the Firebase identity state actually reaches the app shell.
- Web app supports email-code sign-in and Firebase Google popup sign-in.
- Mobile app supports email-code sign-in and Firebase Google ID-token sign-in.
- Email codes are generated server-side, stored as HMAC digests in MongoDB, sent through Resend, expire after 10 minutes, and are limited to five verification attempts. Requests are rate-limited to one per email per minute.
- Shared auth supports either Firebase ID tokens or signed email-code sessions. Native email sessions persist through AsyncStorage; web email sessions persist through localStorage.
- Shared `@qoin/core` auth adapter observes Firebase auth state, obtains refreshed Firebase ID tokens, calls the API identity endpoint, and attaches refreshed tokens to authenticated API, preference, wallet and research requests.
- Rust API verifies Firebase Secure Token ID tokens with RS256 JWKS, cached signing keys and refresh-on-unknown-kid, project audience, issuer, expiry and subject checks.
- Verified Firebase identity maps to a deterministic owner-scoped MongoDB ID derived from `firebase_project_id + firebase_uid`; email is profile metadata, never the identity key.
- `/api/v1/auth/me` creates/updates the Funspot-owned user record from the verified identity.
- Email-code identities and Firebase identities currently use separate owner IDs. They are not silently linked by matching email addresses; linking existing data requires a separate explicit, audited account-link flow.

## Required environment

Backend (Render/API process):

```dotenv
FIREBASE_PROJECT_ID=funzy-d56d7
```

Set `QOIN_AUTH_SECRET` (at least 32 characters), `QOIN_RESEND_API_KEY`, and `QOIN_AUTH_EMAIL_FROM` to a sender address verified in Resend. Render generates `QOIN_AUTH_SECRET`; the Resend key and sender must be entered in the service environment. Email codes are signed with this secret; it is not used to verify Firebase tokens. No Firebase service-account key is required for ID-token verification; the backend downloads Google's public JWKS.

Mobile client (set the API URL to your deployed Axum/Drogon public API in production):

```dotenv
EXPO_PUBLIC_QOIN_API_URL=http://127.0.0.1:8080
EXPO_PUBLIC_FIREBASE_API_KEY=AIzaSyAJx50VfAYcAa_C-9OxFaXNb_UYBYWv3BM
EXPO_PUBLIC_FIREBASE_AUTH_DOMAIN=funzy-d56d7.firebaseapp.com
EXPO_PUBLIC_FIREBASE_PROJECT_ID=funzy-d56d7
EXPO_PUBLIC_FIREBASE_STORAGE_BUCKET=funzy-d56d7.firebasestorage.app
EXPO_PUBLIC_FIREBASE_MESSAGING_SENDER_ID=661929781606
EXPO_PUBLIC_FIREBASE_APP_ID=1:661929781606:android:56a13272d99e6865f780a7
EXPO_PUBLIC_FIREBASE_IOS_API_KEY=AIzaSyDQ2Fc0xTxvCZFdD47vc8ls0LNfzvVz5So
EXPO_PUBLIC_FIREBASE_IOS_APP_ID=1:661929781606:ios:f5a7aa65f4440bfcf780a7
EXPO_PUBLIC_GOOGLE_ANDROID_CLIENT_ID=661929781606-c3lj4r1ufg1350tdd8vsdlemois1j1cb.apps.googleusercontent.com
EXPO_PUBLIC_GOOGLE_WEB_CLIENT_ID=661929781606-i8b8cvrbhig3sddfstupqmt0d9n5h4qf.apps.googleusercontent.com
EXPO_PUBLIC_GOOGLE_IOS_CLIENT_ID=
```

Web client (Vite):

```dotenv
VITE_QOIN_API_URL=http://127.0.0.1:8080
VITE_FIREBASE_API_KEY=AIzaSyCWMGz6AIRXgu7GVZiJWlkvO6tVZADf5tY
VITE_FIREBASE_AUTH_DOMAIN=funzy-d56d7.firebaseapp.com
VITE_FIREBASE_PROJECT_ID=funzy-d56d7
VITE_FIREBASE_STORAGE_BUCKET=funzy-d56d7.firebasestorage.app
VITE_FIREBASE_MESSAGING_SENDER_ID=661929781606
VITE_FIREBASE_APP_ID=1:661929781606:web:3f306a659ae64ac7f780a7
```

The Firebase API keys, app IDs and OAuth client IDs above are public client configuration, not service-account credentials. The Web OAuth client is also used by Expo's native Google ID-token flow. The iOS app has its own Firebase API key/app ID, selected by the native config; a separate Google iOS OAuth client ID is still required and is intentionally left blank above. Enable Google in Firebase Authentication and register the production web app's authorized domain. The Android OAuth client is registered for package `com.tech.Funzy` and the Future/Funspot upload-key SHA-1; verify the release keystore fingerprint before building.

## Verification still required

CI and real-provider checks are required before calling authentication production-verified. Specifically verify:
1. Rust workspace build/tests, including JWKS rotation and invalid token cases.
2. Web TypeScript/Vite production build.
3. Expo TypeScript/native bundle and Google sign-in using the actual configured OAuth client IDs and signing certificate.
4. Email delivery with the production Resend key and verified sender; verify request, correct code, wrong code, expiry, resend limit, and returning email session.
5. Confirm Firebase and email identities each access only their own MongoDB owner-scoped records.
6. Render deployment with `FIREBASE_PROJECT_ID=funzy-d56d7` and the email environment values, then exercise `/api/v1/auth/me` and owner-isolated protected routes using real Firebase and email-code tokens.

## Still separate work

- Firebase Storage is initialized in the mobile client, but UID-scoped Storage rules have not been copied/deployed or tested. Do not enable uploads until rules are reviewed.
- FCM device registration and backend HTTP v1 sending are not ported.
- Existing legacy email-code accounts are not automatically merged with Firebase identities. Preserve their Mongo data until an explicit account-link flow is implemented.
- Do not import Future's MongoDB, agent/workspace backend, service-account secrets or application business logic.

Funspot's MongoDB remains independent. Only Firebase project identity and explicitly reviewed Firebase client services are shared.
