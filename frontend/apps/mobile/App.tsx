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
import { SafeAreaProvider, useSafeAreaInsets } from "react-native-safe-area-context";
import { setQoinAuthStorage, subscribeQoinAuth } from "@qoin/core";

setQoinAuthStorage(AsyncStorage);


import { LoginScreen } from "./src/screens/LoginScreen";
import { ArchiveExploreScreen } from "./src/screens/ArchiveExploreScreen";
import { WalletScreen } from "./src/screens/WalletScreen";


export type RootStackParamList = { Login: undefined; Dashboard: undefined; Wallet: undefined };
const Stack = createNativeStackNavigator<RootStackParamList>();

type MainTab = "Archive" | "Forex" | "Stocks" | "Derivatives";
type MainTabsProps = NativeStackScreenProps<RootStackParamList, "Dashboard">;
type WalletProps = NativeStackScreenProps<RootStackParamList, "Wallet">;

function WalletRoute({ navigation }: WalletProps) {
  return <WalletScreen onAuthRequested={() => navigation.navigate("Login")} onBack={() => navigation.goBack()} />;
}

function TabBar({ current, onChange, visible, bottomInset }: { current: MainTab; onChange: (tab: MainTab) => void; visible: boolean; bottomInset: number }) {
  return (
    <Animated.View pointerEvents={visible ? "auto" : "none"} style={[styles.tabBar, { bottom: bottomInset + 8, opacity: visible ? 1 : 0, transform: [{ translateY: visible ? 0 : 72 }] }]} accessibilityRole="tablist">
      {(["Archive", "Forex", "Derivatives", "Stocks"] as MainTab[]).map((tab) => {
        const active = current === tab;
        return (
          <Pressable key={tab} accessibilityRole="tab" accessibilityLabel={tab} accessibilityState={{ selected: active }} onPress={() => onChange(tab)} style={[styles.tabItem, active && styles.tabItemActive]}>
            {tab === "Archive" ? (
              <Svg width={19} height={19} viewBox="0 0 24 24">
                <Path d="M4 7.5h16v12H4zM3 4.5h18v3H3zM9 11.5h6" fill="none" stroke={active ? "#F0B90B" : "#848E9C"} strokeWidth={1.8} strokeLinecap="round" strokeLinejoin="round" />
              </Svg>
            ) : tab === "Forex" ? (
              <Svg width={19} height={19} viewBox="0 0 24 24">
                <Circle cx={12} cy={12} r={8.5} fill="none" stroke={active ? "#F0B90B" : "#848E9C"} strokeWidth={1.7} />
                <Path d="M4 12h16M12 3.5c2.2 2.3 3.2 5.1 3.2 8.5s-1 6.2-3.2 8.5c-2.2-2.3-3.2-5.1-3.2-8.5S9.8 5.8 12 3.5Z" fill="none" stroke={active ? "#F0B90B" : "#848E9C"} strokeWidth={1.5} />
              </Svg>
            ) : tab === "Stocks" ? (
              <Svg width={19} height={19} viewBox="0 0 24 24">
                <Path d="M4 19.5V13M10 19.5V8M16 19.5V4.5M22 19.5H2" fill="none" stroke={active ? "#F0B90B" : "#848E9C"} strokeWidth={1.8} strokeLinecap="round" strokeLinejoin="round" />
              </Svg>
            ) : (
              <Svg width={19} height={19} viewBox="0 0 24 24">
                <Path d="M4 18.5 9 13l3 2.5 7-8M14 7.5h5v5" fill="none" stroke={active ? "#F0B90B" : "#848E9C"} strokeWidth={1.8} strokeLinecap="round" strokeLinejoin="round" />
                <Path d="M4 21h16" fill="none" stroke={active ? "#F0B90B" : "#848E9C"} strokeWidth={1.5} strokeLinecap="round" />
              </Svg>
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
        <ArchiveExploreScreen mode={tab} onAuthRequested={() => navigation.navigate("Login")} onWalletRequested={() => navigation.navigate("Wallet")} onHeaderVisibilityChange={setChromeVisible} onNavigateTab={(nextTab) => { setChromeVisible(true); setTab(nextTab); }} />
      </View>
      <TabBar bottomInset={insets.bottom} current={tab} onChange={(nextTab) => { setChromeVisible(true); setTab(nextTab); }} visible={chromeVisible} />
    </View>
  );
}

export default function App() {
  const [fontsLoaded] = useFonts({ DMSans_400Regular, DMSans_500Medium, DMSans_700Bold });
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

  if (!fontsLoaded) return null;

  return (
    <QoinQueryProvider persister={nativeQoinPersister} synchronousHydration>
      <SafeAreaProvider>
        <NavigationContainer>
          <StatusBar style="light" backgroundColor="#0B0E11" />
          {authReady ? (
            <Stack.Navigator screenOptions={{ headerShown: false }}>
              {authenticatedUser ? (
                <>
                  <Stack.Screen name="Dashboard" component={MainTabs} />
                  <Stack.Screen name="Wallet" component={WalletRoute} options={{ headerShown: false, animation: "slide_from_right" }} />
                </>
              ) : <Stack.Screen name="Login" component={LoginScreen} />}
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
  tabBar: { position: "absolute", alignSelf: "center", bottom: 8, flexDirection: "row", alignItems: "center", gap: 4, backgroundColor: "#181A20", borderWidth: 1, borderColor: "#2B3139", borderRadius: 999, padding: 4, zIndex: 20, elevation: 6, shadowColor: "#000000", shadowOpacity: 0.10, shadowRadius: 10, shadowOffset: { width: 0, height: 4 } },
  tabItem: { width: 44, height: 44, alignItems: "center", justifyContent: "center", borderRadius: 999, backgroundColor: "transparent" },
  tabItemActive: { backgroundColor: "transparent" },
});
