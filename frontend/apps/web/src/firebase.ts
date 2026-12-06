import { getApp, getApps, initializeApp } from "firebase/app";
import { getAuth, GoogleAuthProvider, onAuthStateChanged, signInWithPopup, signOut } from "firebase/auth";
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
    ? onAuthStateChanged(auth, (user) => callback(asQoinUser(user)))
    : (() => { callback(null); return () => undefined; })(),
  signOut: async () => { if (auth) await signOut(auth); },
});
export async function signInWithGoogle(): Promise<void> {
  if (!auth) throw new Error("Firebase is not configured. Add the VITE_FIREBASE_* client values.");
  await signInWithPopup(auth, new GoogleAuthProvider());
}
