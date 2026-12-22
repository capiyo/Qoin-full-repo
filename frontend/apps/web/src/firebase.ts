import { getApp, getApps, initializeApp } from "firebase/app";
import { getAuth, GoogleAuthProvider, onIdTokenChanged, signInWithCredential, signInWithPopup, signOut } from "firebase/auth";
import { setQoinFirebaseAuthAdapter } from "@qoin/core";

(globalThis as typeof globalThis & { __QOIN_API_URL?: string }).__QOIN_API_URL = import.meta.env.VITE_QOIN_API_URL;

const config = {
  apiKey: import.meta.env.VITE_FIREBASE_API_KEY,
  authDomain: import.meta.env.VITE_FIREBASE_AUTH_DOMAIN,
  projectId: import.meta.env.VITE_FIREBASE_PROJECT_ID,
  storageBucket: import.meta.env.VITE_FIREBASE_STORAGE_BUCKET,
  messagingSenderId: import.meta.env.VITE_FIREBASE_MESSAGING_SENDER_ID,
  appId: import.meta.env.VITE_FIREBASE_APP_ID,
};
export const firebaseConfigured = Object.values(config).every((value) => typeof value === "string" && value.length > 0);
const app = firebaseConfigured ? (getApps().length ? getApp() : initializeApp(config)) : null;
export const auth = app ? getAuth(app) : null;

const asQoinUser = (user: import("firebase/auth").User | null) => user ? ({
  uid: user.uid, email: user.email, displayName: user.displayName, photoURL: user.photoURL,
}) : null;
setQoinFirebaseAuthAdapter({
  currentUser: () => asQoinUser(auth?.currentUser ?? null),
  getIdToken: async () => auth?.currentUser ? auth.currentUser.getIdToken() : null,
  onAuthStateChanged: (callback) => auth
    ? onIdTokenChanged(auth, (user) => callback(asQoinUser(user)))
    : (() => { callback(null); return () => undefined; })(),
  signOut: async () => { if (auth) await signOut(auth); },
});
export async function signInWithGoogle(): Promise<void> {
  if (!auth) throw new Error("Firebase is not configured. Add the VITE_FIREBASE_* client values.");

  const runtime = globalThis as typeof globalThis & { __TAURI_INTERNALS__?: unknown };
  if (runtime.__TAURI_INTERNALS__) {
    const clientId = import.meta.env.VITE_GOOGLE_DESKTOP_CLIENT_ID?.trim();
    const clientSecret = import.meta.env.VITE_GOOGLE_DESKTOP_CLIENT_SECRET?.trim();
    if (!clientId || !clientSecret) {
      throw new Error("Desktop Google sign-in is not configured. Set both VITE_GOOGLE_DESKTOP_CLIENT_ID and VITE_GOOGLE_DESKTOP_CLIENT_SECRET from the same Google OAuth Desktop client.");
    }
    // Tauri performs Authorization Code + PKCE in the system browser and
    // returns only the Google OpenID ID token to the WebView.
    const { invoke } = await import("@tauri-apps/api/core");
    const idToken = await invoke<string>("google_oauth_sign_in", { clientId, clientSecret });
    if (!idToken) throw new Error("Google did not return an ID token.");
    await signInWithCredential(auth, GoogleAuthProvider.credential(idToken));
    return;
  }

  await signInWithPopup(auth, new GoogleAuthProvider());
}
