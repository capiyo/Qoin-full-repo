# Qoin Desktop

Qoin Desktop is the native desktop client in the monorepo. It packages the shared React/Vite client in a Tauri 2 shell; it does not fork market, portfolio, authentication, strategy, or risk logic.

## Development

Requirements: Node.js, pnpm 9, Rust stable, and the native build prerequisites for Tauri on your operating system.

From the repository root:

```bash
pnpm install
pnpm dev:desktop
```

The desktop shell starts the shared web app on Vite and opens it in a native window. The seven-domain Mechanics screen uses a perspective WebGL renderer with lit triangle-mesh nodes, depth-tested 3D connections, orbit/zoom controls and DOM labels. Live node positions come from the authenticated Axum 3D simulation API; historical replay uses the positions recorded with each replay frame. The renderer is read-only and does not submit orders. The native Rust vector-motion command remains available to desktop-native workflows, while the shared Mechanics screen uses the same WebGL implementation in browser and Tauri. The local Drogon gateway remains at `http://127.0.0.1:8080` by default; start the Rust engine and gateway separately using the root scripts.

## Build installers

```bash
pnpm build:desktop
```

Tauri builds platform-native bundles for the operating system on which the command runs. Windows installers should be built on Windows, macOS bundles on macOS, and Linux packages on a supported Linux runner. CI should use a matrix for cross-platform release artifacts.

## Security and execution boundary

The desktop app uses the same Firebase identity and gateway/API contracts as web and mobile. It does not embed provider secrets, MongoDB credentials, exchange credentials, or model keys. It has no native filesystem, shell, updater, or order-execution permissions in its default capability set. Qoin remains in research/paper mode; desktop packaging does not enable live trading.

## Google sign-in (Tauri)

Desktop Google sign-in uses the installed-application OAuth flow, not the WebView popup flow:

1. In the same Google Cloud project used by Firebase Authentication (`funzy-d56d7`), create an OAuth 2.0 client with application type **Desktop app**.
2. Configure the Google OAuth consent screen and enable the Google provider in Firebase Authentication.
3. Set `VITE_GOOGLE_DESKTOP_CLIENT_ID` and `VITE_GOOGLE_DESKTOP_CLIENT_SECRET` in the environment used to build the desktop app. Both values must belong to that Desktop OAuth client. The desktop client secret is shipped with a public native app and is **not a confidential secret**; PKCE and the one-time state value protect the authorization-code exchange.
4. Rebuild the desktop app after changing either value.

At sign-in, Qoin opens the system browser, binds a temporary callback listener to `127.0.0.1` on an ephemeral port, validates OAuth state, exchanges the code using PKCE, and gives the Google OpenID ID token to Firebase Auth. Firebase then owns the signed-in session and ID-token refresh. No Google access or refresh token is stored by Qoin's OAuth callback.

The Google Desktop OAuth client is distinct from the Firebase Web OAuth client. Do not use the Web client ID as the desktop client ID. Desktop sign-in cannot complete until the matching Desktop OAuth client credentials are configured. CI source/build checks do not replace a real sign-in test against the configured Google Cloud and Firebase project.
