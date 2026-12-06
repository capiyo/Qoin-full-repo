import React, { useEffect, useState } from "react";
import AsyncStorage from "@react-native-async-storage/async-storage";
import "./src/firebase";
import { StatusBar } from "expo-status-bar";
import { NavigationContainer } from "@react-navigation/native";
import { createNativeStackNavigator, type NativeStackScreenProps } from "@react-navigation/native-stack";
import { clearQoinPrivateCache } from "@qoin/cache";
import { QoinQueryProvider } from "../../packages/cache/src/QueryProvider";
import { nativeQoinPersister } from "../../packages/cache/src/persistence/nativePersister";
import { Animated, View, Pressable, StyleSheet } from "react-native";
import Svg, { Path, Circle } from "react-native-svg";
import { useFonts, DMSans_400Regular, DMSans_500Medium, DMSans_700Bold } from "@expo-google-fonts/dm-sans";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { setQoinAuthStorage, subscribeQoinAuth } from "@qoin/core";

setQoinAuthStorage(AsyncStorage);

import { LoginScreen } from "./src/screens/LoginScreen";
import { ArchiveExploreScreen } from "./src/screens/ArchiveExploreScreen";
import { WalletScreen } from "./src/screens/WalletScreen";


export type RootStackParamList = { Login: undefined; Dashboard: undefined };
const Stack = createNativeStackNavigator<RootStackParamList>();

type MainTab = "Archive" | "Explore" | "Wallet";
type MainTabsProps = NativeStackScreenProps<RootStackParamList, "Dashboard">;

function TabBar({ current, onChange, visible }: { current: MainTab; onChange: (tab: MainTab) => void; visible: boolean }) {
  return (
    <Animated.View pointerEvents={visible ? "auto" : "none"} style={[styles.tabBar, { opacity: visible ? 1 : 0, transform: [{ translateY: visible ? 0 : 72 }] }]} accessibilityRole="tablist">
      {(["Archive", "Explore", "Wallet"] as MainTab[]).map((tab) => {
        const active = current === tab;
        return (
          <Pressable key={tab} accessibilityRole="tab" accessibilityLabel={tab} accessibilityState={{ selected: active }} onPress={() => onChange(tab)} style={[styles.tabItem, active && styles.tabItemActive]}>
            {tab === "Archive" ? (
              <Svg width={19} height={19} viewBox="0 0 24 24">
                <Path d="M4 7.5h16v12H4zM3 4.5h18v3H3zM9 11.5h6" fill="none" stroke={active ? "#2563EB" : "#7B8494"} strokeWidth={1.8} strokeLinecap="round" strokeLinejoin="round" />
              </Svg>
            ) : tab === "Explore" ? (
              <Svg width={19} height={19} viewBox="0 0 24 24">
                <Circle cx={10.8} cy={10.8} r={6.3} fill="none" stroke={active ? "#2563EB" : "#7B8494"} strokeWidth={1.8} />
                <Path d="m15.5 15.5 4.2 4.2" fill="none" stroke={active ? "#2563EB" : "#7B8494"} strokeWidth={1.8} strokeLinecap="round" />
              </Svg>
            ) : (
              <Svg width={19} height={19} viewBox="0 0 24 24">
                <Path d="M4 7.5h16v12H4zM4 11h16M8 15h3" fill="none" stroke={active ? "#2563EB" : "#7B8494"} strokeWidth={1.8} strokeLinecap="round" strokeLinejoin="round" />
              </Svg>
            )}
          </Pressable>
        );
      })}
    </Animated.View>
  );
}

function MainTabs({ navigation }: MainTabsProps) {
  const [tab, setTab] = useState<MainTab>("Explore");
  const [chromeVisible, setChromeVisible] = useState(true);
  return (
    <View style={styles.main}>
      <View style={styles.screen}>
        {tab === "Wallet" ? <WalletScreen onAuthRequested={() => navigation.navigate("Login")} /> : <ArchiveExploreScreen mode={tab} onAuthRequested={() => navigation.navigate("Login")} onHeaderVisibilityChange={setChromeVisible} onNavigateTab={(nextTab) => { setChromeVisible(true); setTab(nextTab); }} />}
      </View>
      <TabBar current={tab} onChange={(nextTab) => { setChromeVisible(true); setTab(nextTab); }} visible={chromeVisible} />
    </View>
  );
}

export default function App() {
  useFonts({ DMSans_400Regular, DMSans_500Medium, DMSans_700Bold });
  const [authReady, setAuthReady] = useState(false);
  const [authenticatedUser, setAuthenticatedUser] = useState(false);
  const previousUserId = React.useRef<string | null | undefined>(undefined);
  useEffect(() => {
    let generation = 0;
    return subscribeQoinAuth(async (user) => {
      const requestGeneration = ++generation;
      const nextUserId = user?.uid ?? null;
      const accountChanged = previousUserId.current !== undefined && previousUserId.current !== nextUserId;
      previousUserId.current = nextUserId;
      if (accountChanged) {
        setAuthReady(false);
        setAuthenticatedUser(false);
        await clearQoinPrivateCache();
      }
      if (requestGeneration !== generation) return;
      setAuthenticatedUser(Boolean(user));
      setAuthReady(true);
    });
  }, []);

  return (
    <QoinQueryProvider persister={nativeQoinPersister}>
      <SafeAreaProvider>
        <NavigationContainer>
          <StatusBar style="dark" backgroundColor="#FFFFFF" />
          {authReady ? (
            <Stack.Navigator screenOptions={{ headerShown: false }}>
              {authenticatedUser ? <Stack.Screen name="Dashboard" component={MainTabs} /> : <Stack.Screen name="Login" component={LoginScreen} />}
            </Stack.Navigator>
          ) : null}
        </NavigationContainer>
      </SafeAreaProvider>
    </QoinQueryProvider>
  );
}

const styles = StyleSheet.create({
  main: { flex: 1, backgroundColor: "#FFFFFF" },
  screen: { flex: 1 },
  tabBar: { position: "absolute", alignSelf: "center", bottom: 16, flexDirection: "row", alignItems: "center", gap: 4, backgroundColor: "#FFFFFF", borderWidth: 1, borderColor: "#E5EAF2", borderRadius: 999, padding: 4, zIndex: 20, elevation: 6, shadowColor: "#000000", shadowOpacity: 0.10, shadowRadius: 10, shadowOffset: { width: 0, height: 4 } },
  tabItem: { width: 44, height: 44, alignItems: "center", justifyContent: "center", borderRadius: 999, backgroundColor: "transparent" },
  tabItemActive: { backgroundColor: "#EEF3FF" },
});
