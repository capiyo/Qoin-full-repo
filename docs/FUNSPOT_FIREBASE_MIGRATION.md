# Funspot Firebase identity migration

This development branch ports Qoin's user sign-in to the same Firebase project used by Future. Firebase is used only for identity and client services; Funspot's own MongoDB remains authoritative for profiles, Archive, payments, research, trading preferences and account-owned data.

## Shared native identity

- Firebase project: `funzy-d56d7`
- Android application ID: `com.tech.Funzy`
- iOS bundle identifier: `com.futa.clasha`
- Sign-in provider: Google through Firebase Authentication

The Android package is intentionally identical to Future's package for this development phase. Android cannot install both apps side-by-side; installing one updates/replaces the other. Separate registrations and package IDs can be introduced later.

## Implemented on this branch

- Expo app identity renamed to Funspot and Android package set to `com.tech.Funzy`.
- Native Firebase Auth initializes with AsyncStorage persistence in `firebase.native.ts`; the generic Firebase entry uses the platform default. Both register the shared auth adapter.
- Mobile startup imports the Firebase adapter before subscribing to shared Qoin auth, so the Firebase identity state actually reaches the app shell.
- Web app now uses Firebase Google popup sign-in.
- Shared `@qoin/core` auth adapter observes Firebase auth state, obtains refreshed Firebase ID tokens, calls the API identity endpoint, and attaches refreshed tokens to authenticated API, preference, wallet and research requests.
- Rust API verifies Firebase Secure Token ID tokens with RS256 JWKS, cached signing keys and refresh-on-unknown-kid, project audience, issuer, expiry and subject checks.
- Verified Firebase identity maps to a deterministic owner-scoped MongoDB ID derived from `firebase_project_id + firebase_uid`; email is profile metadata, never the identity key.
- `/api/v1/auth/me` creates/updates the Funspot-owned user record from the verified identity.
- Legacy Qoin email-code sessions remain as a temporary compatibility path. They are not silently linked to Firebase users by email. Existing account data must be linked through a separate explicit, audited migration before legacy auth is removed.

## Required environment

Backend (Render/API process):

```dotenv
FIREBASE_PROJECT_ID=funzy-d56d7
```

Keep `QOIN_AUTH_SECRET` only while legacy email-code sessions are still enabled. It is not used to verify Firebase tokens. No Firebase service-account key is required for ID-token verification; the backend downloads Google's public JWKS.

Mobile client:

```dotenv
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
VITE_FIREBASE_API_KEY=AIzaSyCWMGz6AIRXgu7GVZiJWlkvO6tVZADf5tY
VITE_FIREBASE_AUTH_DOMAIN=funzy-d56d7.firebaseapp.com
VITE_FIREBASE_PROJECT_ID=funzy-d56d7
VITE_FIREBASE_STORAGE_BUCKET=funzy-d56d7.firebasestorage.app
VITE_FIREBASE_MESSAGING_SENDER_ID=661929781606
VITE_FIREBASE_APP_ID=1:661929781606:web:3f306a659ae64ac7f780a7
```

The Firebase API keys, app IDs and OAuth client IDs above are public client configuration, not service-account credentials. The Web OAuth client is also used by Expo's native Google ID-token flow. The iOS app has its own Firebase API key/app ID, selected by the native config; a separate Google iOS OAuth client ID is still required and is intentionally left blank above. Enable Google in Firebase Authentication and register the production web app's authorized domain. The Android OAuth client is registered for package `com.tech.Funzy` and the Future/Funspot upload-key SHA-1; verify the release keystore fingerprint before building.

## Verification still required

The repository connector can commit source changes but cannot run the local Rust/Expo/Vite builds in your development environment. CI must pass before this branch is considered build-verified. Specifically verify:
1. Rust workspace build/tests, including JWKS rotation and invalid token cases.
2. Web TypeScript/Vite production build.
3. Expo TypeScript/native build and Google sign-in using the actual configured OAuth client IDs and signing certificate.
4. Render deployment with `FIREBASE_PROJECT_ID=funzy-d56d7`, then exercise `/api/v1/auth/me` and owner-isolated protected routes using a real Firebase ID token.

## Still separate work

- Firebase Storage is initialized in the mobile client, but UID-scoped Storage rules have not been copied/deployed or tested. Do not enable uploads until rules are reviewed.
- FCM device registration and backend HTTP v1 sending are not ported.
- Existing legacy email-code accounts are not automatically merged with Firebase identities. Preserve their Mongo data until an explicit account-link flow is implemented.
- Do not import Future's MongoDB, agent/workspace backend, service-account secrets or application business logic.

Funspot's MongoDB remains independent. Only Firebase project identity and explicitly reviewed Firebase client services are shared.
