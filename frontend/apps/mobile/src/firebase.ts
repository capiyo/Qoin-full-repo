import { getApp, getApps, initializeApp } from "firebase/app";
import {
  getAuth,
  initializeAuth,
  getReactNativePersistence,
  GoogleAuthProvider,
  signInWithCredential,
  signOut,
  onIdTokenChanged,
  type Auth,
  type User,
} from "firebase/auth";
import AsyncStorage from "@react-native-async-storage/async-storage";
import { setQoinFirebaseAuthAdapter } from "@qoin/core";
import { getStorage } from "firebase/storage";

const config = {
  apiKey: process.env.EXPO_PUBLIC_FIREBASE_API_KEY,
  authDomain: process.env.EXPO_PUBLIC_FIREBASE_AUTH_DOMAIN,
  projectId: process.env.EXPO_PUBLIC_FIREBASE_PROJECT_ID,
  storageBucket: process.env.EXPO_PUBLIC_FIREBASE_STORAGE_BUCKET,
  messagingSenderId: process.env.EXPO_PUBLIC_FIREBASE_MESSAGING_SENDER_ID,
  appId: process.env.EXPO_PUBLIC_FIREBASE_APP_ID,
};
export const firebaseConfigured = Object.values(config).every((value) => typeof value === "string" && value.length > 0);
export const firebaseApp = firebaseConfigured ? (getApps().length ? getApp() : initializeApp(config)) : null;

function initializePersistentAuth(): Auth | null {
  if (!firebaseApp) return null;
  try {
    return initializeAuth(firebaseApp, {
      persistence: getReactNativePersistence(AsyncStorage),
    });
  } catch (error) {
    // Expo Fast Refresh can evaluate this module again after Firebase Auth is initialized.
    if (typeof error === "object" && error !== null && "code" in error && error.code === "auth/already-initialized") {
      return getAuth(firebaseApp);
    }
    throw error;
  }
}

export const auth = initializePersistentAuth();
export const storage = firebaseApp ? getStorage(firebaseApp) : null;

const asQoinUser = (user: User | null) => user ? ({
  uid: user.uid, email: user.email, displayName: user.displayName, photoURL: user.photoURL,
}) : null;

// Register the Firebase adapter before App subscribes to Qoin auth state. The
// shared core then verifies the ID token through Funspot's own API and uses
// refreshed Firebase tokens on all owner-scoped API requests.
setQoinFirebaseAuthAdapter({
  currentUser: () => asQoinUser(auth?.currentUser ?? null),
  getIdToken: async () => auth?.currentUser ? auth.currentUser.getIdToken() : null,
  onAuthStateChanged: (callback) => auth
    ? onIdTokenChanged(auth, (user) => callback(asQoinUser(user)))
    : (() => { callback(null); return () => undefined; })(),
  signOut: async () => { if (auth) await signOut(auth); },
});

export async function signInWithGoogleIdToken(idToken: string): Promise<User> {
  if (!auth) throw new Error("Firebase is not configured. Add the Funspot Firebase client environment values.");
  if (!idToken) throw new Error("Google did not return an ID token. Check the OAuth client configuration.");
  const result = await signInWithCredential(auth, GoogleAuthProvider.credential(idToken));
  return result.user;
}
export async function signOutFunspot(): Promise<void> {
  if (auth) await signOut(auth);
}
export const onAuthStateChanged = onIdTokenChanged;
