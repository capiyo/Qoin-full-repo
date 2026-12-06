import React, { useEffect, useState } from "react";
import { View, Text, Pressable, StyleSheet, ActivityIndicator } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";
import * as WebBrowser from "expo-web-browser";
import * as Google from "expo-auth-session/providers/google";
import { firebaseConfigured, signInWithGoogleIdToken } from "../firebase";

WebBrowser.maybeCompleteAuthSession();

export function LoginScreen() {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [request, response, promptAsync] = Google.useIdTokenAuthRequest({
    androidClientId: process.env.EXPO_PUBLIC_GOOGLE_ANDROID_CLIENT_ID,
    webClientId: process.env.EXPO_PUBLIC_GOOGLE_WEB_CLIENT_ID,
    iosClientId: process.env.EXPO_PUBLIC_GOOGLE_IOS_CLIENT_ID,
  });
  useEffect(() => {
    let active = true;
    if (response?.type === "success") {
      const idToken = response.params.id_token;
      if (!idToken) { setError("Google sign-in returned no ID token. Check the OAuth client setup."); return; }
      setBusy(true);
      signInWithGoogleIdToken(idToken)
        .catch((reason: unknown) => { if (active) setError(reason instanceof Error ? reason.message : "Google sign-in failed."); })
        .finally(() => { if (active) setBusy(false); });
    } else if (response?.type === "error") {
      setError("Google sign-in could not be completed. Check the OAuth configuration and try again.");
    }
    return () => { active = false; };
  }, [response]);
  return (
    <SafeAreaView style={styles.screen}>
      <View style={styles.card}>
        <Text style={styles.brand}>Funspot</Text>
        <Text style={styles.subtitle}>Sign in securely with your Google account.</Text>
        {error ? <Text accessibilityRole="alert" style={styles.error}>{error}</Text> : null}
        <Pressable accessibilityRole="button" disabled={!request || busy || !firebaseConfigured} style={[styles.button, (!request || busy || !firebaseConfigured) && styles.disabled]} onPress={() => { setError(null); void promptAsync(); }}>
          {busy ? <ActivityIndicator color="#FFFFFF" /> : <Text style={styles.buttonText}>Continue with Google</Text>}
        </Pressable>
        {!firebaseConfigured ? <Text style={styles.hint}>Firebase client configuration is missing. Add the EXPO_PUBLIC_FIREBASE_* values to the mobile environment.</Text> : null}
      </View>
    </SafeAreaView>
  );
}
const styles = StyleSheet.create({
  screen: { flex: 1, backgroundColor: "#FFFFFF", justifyContent: "center", padding: 20 },
  card: { backgroundColor: "#FFFFFF", borderRadius: 16, padding: 24 },
  brand: { color: "#172033", fontSize: 28, fontWeight: "700", textAlign: "center", marginBottom: 8 },
  subtitle: { color: "#667085", fontSize: 14, textAlign: "center", marginBottom: 24 },
  button: { backgroundColor: "#2563EB", borderRadius: 10, padding: 14, alignItems: "center", minHeight: 48, justifyContent: "center" },
  buttonText: { color: "#FFFFFF", fontWeight: "700" },
  disabled: { opacity: 0.5 },
  error: { color: "#B42318", marginBottom: 14, textAlign: "center" },
  hint: { color: "#667085", marginTop: 14, fontSize: 12, textAlign: "center" },
});
