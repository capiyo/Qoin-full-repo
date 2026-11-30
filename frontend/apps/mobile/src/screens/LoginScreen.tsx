import React, { useEffect, useState } from "react";
import { View, Text as NativeText, type TextProps, Pressable, StyleSheet, ActivityIndicator, Platform } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";
import type { NativeStackScreenProps } from "@react-navigation/native-stack";
import * as AuthSession from "expo-auth-session";
import * as Google from "expo-auth-session/providers/google";
import * as WebBrowser from "expo-web-browser";
import { signInQoinWithGoogleIdToken } from "@qoin/core";
import { colors } from "../theme";
import type { RootStackParamList } from "../../App";

WebBrowser.maybeCompleteAuthSession();

function Text(props: TextProps) {
  const flattened = StyleSheet.flatten(props.style);
  const weight = flattened?.fontWeight;
  const fontFamily = flattened?.fontFamily ?? (weight === "700" || weight === "800" || weight === "900" || weight === "bold" ? "DMSans_700Bold" : weight === "500" || weight === "600" ? "DMSans_500Medium" : "DMSans_400Regular");
  return <NativeText {...props} style={[{ fontFamily }, props.style]} />;
}

type Props = NativeStackScreenProps<RootStackParamList, "Login"> & { configurationError?: string };

export function LoginScreen({ configurationError, navigation }: Props) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const webClientId = process.env.EXPO_PUBLIC_GOOGLE_WEB_CLIENT_ID;
  const androidClientId = process.env.EXPO_PUBLIC_GOOGLE_ANDROID_CLIENT_ID;
  const iosClientId = process.env.EXPO_PUBLIC_GOOGLE_IOS_CLIENT_ID;
  const clientIdsConfigured = Boolean(webClientId && (Platform.OS === "android" ? androidClientId : Platform.OS === "ios" ? iosClientId : webClientId));
  const [request, response, promptAsync] = Google.useAuthRequest({
    webClientId,
    androidClientId,
    iosClientId,
    scopes: ["openid", "profile", "email"],
    responseType: AuthSession.ResponseType.IdToken,
    redirectUri: AuthSession.makeRedirectUri({ scheme: "qoin" }),
  });

  useEffect(() => {
    if (response?.type !== "success") return;
    const idToken = response.authentication?.idToken || response.params?.id_token;
    if (!idToken) {
      setBusy(false);
      setError("Google did not return an ID token. Check the mobile OAuth client IDs and redirect configuration.");
      return;
    }
    let active = true;
    setBusy(true);
    setError("");
    void signInQoinWithGoogleIdToken(idToken)
      .then(() => { if (active) navigation.goBack(); })
      .catch((cause: unknown) => { if (active) setError(cause instanceof Error ? cause.message : "Google authentication failed."); })
      .finally(() => { if (active) setBusy(false); });
    return () => { active = false; };
  }, [response, navigation]);

  const submit = async () => {
    setError("");
    if (configurationError) { setError(configurationError); return; }
    if (!clientIdsConfigured || !request) {
      setError("Configure EXPO_PUBLIC_GOOGLE_WEB_CLIENT_ID, EXPO_PUBLIC_GOOGLE_ANDROID_CLIENT_ID and EXPO_PUBLIC_GOOGLE_IOS_CLIENT_ID to enable Google sign-in.");
      return;
    }
    setBusy(true);
    try {
      const result = await promptAsync();
      if (result.type !== "success") {
        setBusy(false);
        if (result.type === "error") setError(result.error?.message || "Google sign-in could not be completed.");
      }
    } catch (cause) {
      setBusy(false);
      setError(cause instanceof Error ? cause.message : "Could not open Google sign-in.");
    }
  };

  return (
    <SafeAreaView style={styles.screen}>
      <View style={styles.card}>
        <View style={styles.mark}><Text style={styles.markText}>q</Text></View>
        <Text style={styles.kicker}>PRIVATE QOIN WORKSPACE</Text>
        <Text style={styles.brand}>Continue to Qoin</Text>
        <Text style={styles.subtitle}>Sign in only when you choose to save research or access private account features. Public market research remains available without an account.</Text>
        {configurationError ? <Text style={styles.error}>{configurationError}</Text> : null}
        {error ? <Text style={styles.error}>{error}</Text> : null}
        <Pressable style={[styles.button, (busy || Boolean(configurationError)) && styles.disabled]} disabled={busy || Boolean(configurationError)} onPress={() => void submit()}>
          {busy ? <ActivityIndicator color="#102016" /> : <Text style={styles.buttonText}>Continue with Google</Text>}
        </Pressable>
        <Pressable style={styles.cancel} disabled={busy} onPress={() => navigation.goBack()}>
          <Text style={styles.cancelText}>Not now</Text>
        </Pressable>
        <Text style={styles.footnote}>Google authentication is secured by Firebase. Qoin never asks for your Google password.</Text>
      </View>
    </SafeAreaView>
  );
}

const styles = StyleSheet.create({
  screen: { flex: 1, backgroundColor: colors.bgPrimary, justifyContent: "center", padding: 20 },
  card: { backgroundColor: colors.bgSecondary, borderColor: colors.border, borderWidth: 1, borderRadius: 22, padding: 24 },
  mark: { width: 42, height: 42, borderRadius: 14, backgroundColor: "#1B3827", alignItems: "center", justifyContent: "center", marginBottom: 18 },
  markText: { color: colors.accent, fontSize: 24, fontWeight: "800" },
  kicker: { color: colors.accent, fontSize: 9, fontWeight: "800", letterSpacing: 2, marginBottom: 9 },
  brand: { color: colors.textPrimary, fontSize: 27, fontWeight: "800" },
  subtitle: { color: colors.textMuted, fontSize: 12, lineHeight: 19, marginTop: 9, marginBottom: 20 },
  button: { backgroundColor: colors.accent, borderRadius: 13, padding: 15, alignItems: "center", marginTop: 8 },
  disabled: { opacity: 0.5 },
  buttonText: { color: "#102016", fontWeight: "800", fontSize: 13 },
  cancel: { alignItems: "center", padding: 14, marginTop: 5 },
  cancelText: { color: colors.textMuted, fontSize: 12, fontWeight: "700" },
  footnote: { color: colors.textMuted, fontSize: 10, textAlign: "center", lineHeight: 16, marginTop: 9 },
  error: { color: "#E0A4A4", fontSize: 11, lineHeight: 16, marginBottom: 8 },
});
