import React, { useEffect, useState } from "react";
import { View, Pressable, StyleSheet, ActivityIndicator, KeyboardAvoidingView, Platform, ScrollView } from "react-native";
import { Text, TextInput } from "../components/Typography";
import { SafeAreaView } from "react-native-safe-area-context";
import * as WebBrowser from "expo-web-browser";
import * as Google from "expo-auth-session/providers/google";
import { requestQoinEmailCode, verifyQoinEmailCode } from "@qoin/core";
import { firebaseConfigured, signInWithGoogleIdToken } from "../firebase";

WebBrowser.maybeCompleteAuthSession();

export function LoginScreen() {
  const [busy, setBusy] = useState(false);
  const [emailBusy, setEmailBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [email, setEmail] = useState("");
  const [code, setCode] = useState("");
  const [codeSent, setCodeSent] = useState(false);
  // These are public OAuth client IDs. Keep committed fallbacks so release builds
  // do not depend on a local .env file being loaded by the build script.
  const [request, response, promptAsync] = Google.useIdTokenAuthRequest({
    androidClientId:
      process.env.EXPO_PUBLIC_GOOGLE_ANDROID_CLIENT_ID ||
      "661929781606-c3lj4r1ufg1350tdd8vsdlemois1j1cb.apps.googleusercontent.com",
    webClientId:
      process.env.EXPO_PUBLIC_GOOGLE_WEB_CLIENT_ID ||
      "661929781606-i8b8cvrbhig3sddfstupqmt0d9n5h4qf.apps.googleusercontent.com",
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

  async function sendCode() {
    setError(null); setEmailBusy(true);
    try { await requestQoinEmailCode(email); setCodeSent(true); setCode(""); }
    catch (reason) { setError(reason instanceof Error ? reason.message : "Could not send the verification code."); }
    finally { setEmailBusy(false); }
  }
  async function confirmCode() {
    setError(null); setEmailBusy(true);
    try { await verifyQoinEmailCode(email, code); }
    catch (reason) { setError(reason instanceof Error ? reason.message : "Email verification failed."); }
    finally { setEmailBusy(false); }
  }

  return (
    <SafeAreaView style={styles.screen}>
      <KeyboardAvoidingView behavior={Platform.OS === "ios" ? "padding" : undefined} style={styles.keyboard}>
        <ScrollView style={styles.cardScroll} contentContainerStyle={styles.card} keyboardShouldPersistTaps="handled">
          <View style={styles.sheetHandle} />
          <Text style={styles.brand}>Qoin</Text>
          <Text style={styles.subtitle}>Sign in or create your account to keep your research in sync.</Text>
          <Text style={styles.fieldLabel}>Email address</Text>
          <TextInput value={email} onChangeText={setEmail} placeholder="you@example.com" placeholderTextColor="#848E9C" selectionColor="#F0B90B" underlineColorAndroid="transparent" autoCapitalize="none" autoComplete="email" keyboardType="email-address" editable={!emailBusy} style={styles.input} accessibilityLabel="Email address" />
          {!codeSent ? (
            <Pressable accessibilityRole="button" disabled={emailBusy || !email.trim()} style={[styles.button, (emailBusy || !email.trim()) && styles.disabled]} onPress={() => void sendCode()}>
              {emailBusy ? <ActivityIndicator color="#0B0E11" /> : <Text style={styles.buttonText}>Continue with email</Text>}
            </Pressable>
          ) : (
            <>
              <Text style={styles.codeHint}>Enter the six-digit code sent to {email}. It expires in 10 minutes.</Text>
              <TextInput value={code} onChangeText={value => setCode(value.replace(/[^0-9]/g, "").slice(0, 6))} placeholder="000000" placeholderTextColor="#848E9C" selectionColor="#F0B90B" underlineColorAndroid="transparent" keyboardType="number-pad" maxLength={6} editable={!emailBusy} style={[styles.input, styles.codeInput]} accessibilityLabel="Six-digit email verification code" />
              <Pressable accessibilityRole="button" disabled={emailBusy || code.length !== 6} style={[styles.button, (emailBusy || code.length !== 6) && styles.disabled]} onPress={() => void confirmCode()}>
                {emailBusy ? <ActivityIndicator color="#0B0E11" /> : <Text style={styles.buttonText}>Verify email and continue</Text>}
              </Pressable>
              <Pressable accessibilityRole="button" disabled={emailBusy} onPress={() => void sendCode()} style={styles.textButton}><Text style={styles.textButtonLabel}>Resend code</Text></Pressable>
              <Pressable accessibilityRole="button" disabled={emailBusy} onPress={() => { setCodeSent(false); setCode(""); setError(null); }} style={styles.textButton}><Text style={styles.textButtonLabel}>Change email address</Text></Pressable>
            </>
          )}
          <View style={styles.separator}><View style={styles.rule} /><Text style={styles.orText}>OR</Text><View style={styles.rule} /></View>
          <Pressable accessibilityRole="button" disabled={!request || busy || !firebaseConfigured} style={[styles.googleButton, (!request || busy || !firebaseConfigured) && styles.disabled]} onPress={() => { setError(null); void promptAsync(); }}>
            {busy ? <ActivityIndicator color="#F0B90B" /> : <Text style={styles.googleButtonText}>Continue with Google</Text>}
          </Pressable>
          {error ? <Text accessibilityRole="alert" style={styles.error}>{error}</Text> : null}
          {!firebaseConfigured ? <Text style={styles.hint}>Google sign-in needs Firebase configuration. Email sign-in remains available when the API email service is configured.</Text> : null}
        </ScrollView>
      </KeyboardAvoidingView>
    </SafeAreaView>
  );
}
const styles = StyleSheet.create({
  screen: { flex: 1, backgroundColor: "#0B0E11", justifyContent: "flex-end", padding: 0 },
  keyboard: { flex: 1, width: "100%", justifyContent: "flex-end" },
  cardScroll: { width: "100%", height: "50%", maxHeight: "82%", minHeight: 280, flexGrow: 0, backgroundColor: "#0B0E11", borderTopLeftRadius: 20, borderTopRightRadius: 20, borderBottomLeftRadius: 0, borderBottomRightRadius: 0, overflow: "hidden" },
  card: { padding: 24, paddingTop: 14, paddingBottom: 32 },
  sheetHandle: { alignSelf: "center", width: 38, height: 4, borderRadius: 3, backgroundColor: "#5E6673", marginBottom: 18 },
  brand: { color: "#EAECEF", fontSize: 28, fontWeight: "700", textAlign: "center", marginBottom: 8 },
  subtitle: { color: "#848E9C", fontSize: 14, textAlign: "center", marginBottom: 24 },
  fieldLabel: { color: "#B7BDC6", fontSize: 13, fontWeight: "600", marginBottom: 7 },
  input: { borderWidth: 1, borderColor: "#2B3139", borderRadius: 10, paddingHorizontal: 13, paddingVertical: 13, backgroundColor: "#181A20", color: "#EAECEF", fontSize: 15, marginBottom: 12 },
  codeInput: { textAlign: "center", letterSpacing: 8, fontSize: 22, fontWeight: "700" },
  codeHint: { color: "#848E9C", fontSize: 13, lineHeight: 19, marginBottom: 10 },
  button: { backgroundColor: "#F0B90B", borderRadius: 10, padding: 14, alignItems: "center", minHeight: 48, justifyContent: "center" },
  buttonText: { color: "#0B0E11", fontWeight: "700" },
  googleButton: { backgroundColor: "#0B0E11", borderWidth: 1, borderColor: "#2B3139", borderRadius: 10, padding: 14, alignItems: "center", minHeight: 48, justifyContent: "center" },
  googleButtonText: { color: "#F0B90B", fontWeight: "700" },
  separator: { flexDirection: "row", alignItems: "center", gap: 12, marginVertical: 18 },
  rule: { flex: 1, height: 1, backgroundColor: "#2B3139" },
  orText: { color: "#848E9C", fontSize: 11, fontWeight: "600" },
  textButton: { paddingVertical: 10, alignItems: "center" },
  textButtonLabel: { color: "#F0B90B", fontSize: 13, fontWeight: "600" },
  disabled: { opacity: 0.5 },
  error: { color: "#F6465D", marginTop: 14, textAlign: "center" },
  hint: { color: "#848E9C", marginTop: 14, fontSize: 12, textAlign: "center" },
});