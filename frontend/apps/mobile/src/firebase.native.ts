import AsyncStorage from "@react-native-async-storage/async-storage";
import { getApp, getApps, initializeApp } from "firebase/app";
import { Platform } from "react-native";
import { getAuth, initializeAuth, GoogleAuthProvider, signInWithCredential, signOut, onIdTokenChanged, type User } from "firebase/auth";
// @ts-expect-error This helper is exported by Firebase's React Native runtime entry, selected by Expo Metro for native targets.
import { getReactNativePersistence } from "firebase/auth";
import { setQoinFirebaseAuthAdapter } from "@qoin/core";
import { getStorage } from "firebase/storage";

const isIos = Platform.OS === "ios";
const config = {
  apiKey: isIos ? process.env.EXPO_PUBLIC_FIREBASE_IOS_API_KEY : process.env.EXPO_PUBLIC_FIREBASE_API_KEY,
  authDomain: process.env.EXPO_PUBLIC_FIREBASE_AUTH_DOMAIN,
  projectId: process.env.EXPO_PUBLIC_FIREBASE_PROJECT_ID,
  storageBucket: process.env.EXPO_PUBLIC_FIREBASE_STORAGE_BUCKET,
  messagingSenderId: process.env.EXPO_PUBLIC_FIREBASE_MESSAGING_SENDER_ID,
  appId: isIos ? process.env.EXPO_PUBLIC_FIREBASE_IOS_APP_ID : process.env.EXPO_PUBLIC_FIREBASE_APP_ID,
};
export const firebaseConfigured = Object.values(config).every((value) => typeof value === "string" && value.length > 0);
export const firebaseApp = firebaseConfigured ? (getApps().length ? getApp() : initializeApp(config)) : null;

function createAuth() {
  if (!firebaseApp) return null;
  try {
    return initializeAuth(firebaseApp, { persistence: getReactNativePersistence(AsyncStorage) });
  } catch (error) {
    // Expo Fast Refresh may evaluate this module after Firebase Auth is initialized.
    if (typeof error === "object" && error !== null && "code" in error && error.code === "auth/already-initialized") {
      return getAuth(firebaseApp);
    }
    throw error;
  }
}
export const auth = createAuth();
export const storage = firebaseApp ? getStorage(firebaseApp) : null;

const asQoinUser = (user: User | null) => user ? ({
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
