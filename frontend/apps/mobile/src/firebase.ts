import AsyncStorage from "@react-native-async-storage/async-storage";
import { getApp, getApps, initializeApp } from "firebase/app";
import { getAuth, initializeAuth, getReactNativePersistence, GoogleAuthProvider, signInWithCredential, signOut, onAuthStateChanged, type User } from "firebase/auth";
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

function createAuth() {
  if (!firebaseApp) return null;
  try {
    return initializeAuth(firebaseApp, { persistence: getReactNativePersistence(AsyncStorage) });
  } catch {
    return getAuth(firebaseApp);
  }
}
export const auth = createAuth();
export const storage = firebaseApp ? getStorage(firebaseApp) : null;

export async function signInWithGoogleIdToken(idToken: string): Promise<User> {
  if (!auth) throw new Error("Firebase is not configured. Add the Funspot Firebase client environment values.");
  if (!idToken) throw new Error("Google did not return an ID token. Check the OAuth client configuration.");
  const result = await signInWithCredential(auth, GoogleAuthProvider.credential(idToken));
  return result.user;
}
export async function signOutFunspot(): Promise<void> {
  if (auth) await signOut(auth);
}
export { onAuthStateChanged };
