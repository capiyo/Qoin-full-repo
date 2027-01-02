import React, { useEffect, useState } from "react";
import AsyncStorage from "@react-native-async-storage/async-storage";
import "./src/firebase";
import { StatusBar } from "expo-status-bar";
import { NavigationContainer, createNavigationContainerRef } from "@react-navigation/native";
import { createNativeStackNavigator, type NativeStackScreenProps } from "@react-navigation/native-stack";
import { clearQoinPrivateCache } from "@qoin/cache";
import { QoinQueryProvider } from "../../packages/cache/src/QueryProvider";
import { nativeQoinPersister } from "../../packages/cache/src/persistence/nativePersister";
import { Animated, View, Pressable, StyleSheet } from "react-native";
import Svg, { Path, Circle } from "react-native-svg";
import { useFonts, DMSans_400Regular, DMSans_500Medium, DMSans_700Bold } from "@expo-google-fonts/dm-sans";
import { SafeAreaProvider, useSafeAreaInsets } from "react-native-safe-area-context";
import { setQoinAuthStorage, subscribeQoinAuth } from "@qoin/core";

setQoinAuthStorage(AsyncStorage);

import { LoginScreen } from "./src/screens/LoginScreen";
import { ArchiveExploreScreen } from "./src/screens/ArchiveExploreScreen";
import { WalletScreen } from "./src/screens/WalletScreen";
import { SettingsScreen } from "./src/screens/SettingsScreen";
import { PositionsScreen } from "./src/screens/PositionsScreen";
import PokeScreen from "./src/components/PokeScreen";

export type RootStackParamList = { Login: undefined; Dashboard: undefined; Wallet: undefined; Settings: undefined; Positions: undefined };
const Stack = createNativeStackNavigator<RootStackParamList>();
const navigationRef = createNavigationContainerRef<RootStackParamList>();

type MainTab = "Archive" | "Forex" | "Stocks" | "Derivatives" | "Poke";
type MainTabsProps = NativeStackScreenProps<RootStackParamList, "Dashboard">;
type WalletProps = NativeStackScreenProps<RootStackParamList, "Wallet">;

function WalletRoute({ navigation }: WalletProps) {
  return <WalletScreen onAuthRequested={() => navigation.navigate("Login")} onBack={() => navigation.goBack()} />;
}

function TabBar({ current, onChange, visible, bottomInset }: { current: MainTab; onChange: (tab: MainTab) => void; visible: boolean; bottomInset: number }) {
  return (
    <Animated.View pointerEvents={visible ? "auto" : "none"} style={[styles.tabBar, { bottom: bottomInset + 8, opacity: visible ? 1 : 0, transform: [{ translateY: visible ? 0 : 72 }] }]} accessibilityRole="tablist">
      {(["Archive", "Forex", "Stocks", "Derivatives"] as MainTab[]).map((tab) => {
        const active = current === tab;
        return (
          <Pressable key={tab} accessibilityRole="tab" accessibilityLabel={tab} accessibilityState={{ selected: active }} onPress={() => onChange(tab)} style={[styles.tabItem, active && styles.tabItemActive]}>
            {tab === "Archive" ? (
              <Svg width={19} height={19} viewBox="0 0 24 24"><Path d="M4 7.5h16v12H4zM3 4.5h18v3H3zM9 11.5h6" fill="none" stroke={active ? "#F0B90B" : "#848E9C"} strokeWidth={1.8} strokeLinecap="round" strokeLinejoin="round" /></Svg>
            ) : tab === "Forex" ? (
              <Svg width={19} height={19} viewBox="0 0 24 24"><Circle cx={12} cy={12} r={8.5} fill="none" stroke={active ? "#F0B90B" : "#848E9C"} strokeWidth={1.7} /><Path d="M4 12h16M12 3.5c2.2 2.3 3.2 5.1 3.2 8.5s-1 6.2-3.2 8.5c-2.2-2.3-3.2-5.1-3.2-8.5S9.8 5.8 12 3.5Z" fill="none" stroke={active ? "#F0B90B" : "#848E9C"} strokeWidth={1.5} /></Svg>
            ) : tab === "Stocks" ? (
              <Svg width={19} height={19} viewBox="0 0 24 24"><Path d="M4 19.5V13M10 19.5V8M16 19.5V4.5M22 19.5H2" fill="none" stroke={active ? "#F0B90B" : "#848E9C"} strokeWidth={1.8} strokeLinecap="round" strokeLinejoin="round" /></Svg>
            ) : tab === "Poke" ? (
              <Svg width={19} height={19} viewBox="0 0 24 24"><Path d="M3 12h4l2.1-5.2L13 17l2.2-5H21" fill="none" stroke={active ? "#F0B90B" : "#848E9C"} strokeWidth={1.8} strokeLinecap="round" strokeLinejoin="round" /><Circle cx={12} cy={12} r={10} fill="none" stroke={active ? "#F0B90B" : "#848E9C"} strokeWidth={1.2} opacity={0.7} /></Svg>
            ) : (
              <Svg width={19} height={19} viewBox="0 0 24 24"><Path d="M4 18.5 9 13l3 2.5 7-8M14 7.5h5v5" fill="none" stroke={active ? "#F0B90B" : "#848E9C"} strokeWidth={1.8} strokeLinecap="round" strokeLinejoin="round" /><Path d="M4 21h16" fill="none" stroke={active ? "#F0B90B" : "#848E9C"} strokeWidth={1.5} strokeLinecap="round" /></Svg>
            )}
          </Pressable>
        );
      })}
    </Animated.View>
  );
}

function MainTabs({ navigation }: MainTabsProps) {
  const insets = useSafeAreaInsets();
  const [tab, setTab] = useState<MainTab>("Archive");
  const [chromeVisible, setChromeVisible] = useState(true);
  return (
    <View style={styles.main}>
      <View style={styles.screen}>
        {tab === "Poke" ? (
          <PokeScreen onAuthRequested={() => navigation.navigate("Login")} />
        ) : (
          <ArchiveExploreScreen mode={tab}
            onAuthRequested={() => navigation.navigate("Login")}
            onWalletRequested={() => navigation.navigate("Wallet")}
            onSettingsRequested={() => navigation.navigate("Settings")}
            onPositionsRequested={() => navigation.navigate("Positions")}
            onHeaderVisibilityChange={setChromeVisible}
            onNavigateTab={(nextTab) => { setChromeVisible(true); setTab(nextTab); }}
            onNavigatePoke={() => { setChromeVisible(true); setTab("Poke"); }} />
        )}
      </View>
      <TabBar bottomInset={insets.bottom} current={tab} onChange={(nextTab) => { setChromeVisible(true); setTab(nextTab); }} visible={chromeVisible} />
    </View>
  );
}

export default function App() {
  const [fontsLoaded] = useFonts({ DMSans_400Regular, DMSans_500Medium, DMSans_700Bold });
  const [authReady, setAuthReady] = useState(false);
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
        await clearQoinPrivateCache();
      }
      if (requestGeneration !== generation) return;
      setAuthReady(true);
      // Complete the native sign-in/sign-out navigation lifecycle. A successful
      // email-code or Google authentication returns the user to the public app;
      // sign-out also clears any protected route left on the stack.
      if (accountChanged && navigationRef.isReady()) {
        navigationRef.resetRoot({ index: 0, routes: [{ name: "Dashboard" }] });
      }
    });
  }, []);

  if (!fontsLoaded) return null;

  return (
    <QoinQueryProvider persister={nativeQoinPersister} synchronousHydration>
      <SafeAreaProvider>
        <NavigationContainer ref={navigationRef}>
          <StatusBar style="light" backgroundColor="#0B0E11" />
          {authReady ? (
            <Stack.Navigator initialRouteName="Dashboard" screenOptions={{ headerShown: false }}>
              <Stack.Screen name="Dashboard" component={MainTabs} />
              <Stack.Screen name="Login" component={LoginScreen} options={{ animation: "slide_from_bottom", presentation: "modal" }} />
              <Stack.Screen name="Wallet" component={WalletRoute} options={{ headerShown: false, animation: "slide_from_right" }} />
              <Stack.Screen name="Settings" component={SettingsScreen} options={{ headerShown: false, animation: "slide_from_right" }} />
              <Stack.Screen name="Positions" component={PositionsScreen} options={{ headerShown: false, animation: "slide_from_right" }} />
            </Stack.Navigator>
          ) : null}
        </NavigationContainer>
      </SafeAreaProvider>
    </QoinQueryProvider>
  );
}

const styles = StyleSheet.create({
  main: { flex: 1, backgroundColor: "#0B0E11" },
  screen: { flex: 1 },
  tabBar: { position: "absolute", alignSelf: "center", bottom: 8, flexDirection: "row", alignItems: "center", gap: 4, backgroundColor: "transparent", borderWidth: 0, borderColor: "transparent", borderRadius: 0, padding: 4, zIndex: 20, elevation: 0, shadowColor: "transparent", shadowOpacity: 0, shadowRadius: 0, shadowOffset: { width: 0, height: 0 } },
  tabItem: { width: 44, height: 44, alignItems: "center", justifyContent: "center", borderRadius: 0, backgroundColor: "transparent", borderWidth: 0 },
  tabItemActive: { backgroundColor: "transparent", borderWidth: 0 },
});
