import { useEffect, useState } from "react";
import { ActivityIndicator, AppState, View } from "react-native";
import NetInfo from "@react-native-community/netinfo";
import { focusManager, onlineManager } from "@tanstack/react-query";
import * as Font from "expo-font";
import { reportClientError } from "../../packages/contracts/src/errors";
import { FutureQueryProvider } from "../../packages/cache/src/QueryProvider";
import { nativeQueryPersister } from "../../packages/cache/src/persistence/nativePersister";
import { ThemeProvider } from "./theme-provider";
import SessionsScreen from "./screens/SessionsScreen";

type NativeErrorUtils = {
  getGlobalHandler?: () => ((error: Error, isFatal?: boolean) => void) | undefined;
  setGlobalHandler?: (handler: (error: Error, isFatal?: boolean) => void) => void;
};

const DM_SANS_FONTS = {
  DMSans_400Regular: { uri: "https://cdn.jsdelivr.net/fontsource/fonts/dm-sans@5.2.5/latin-400-normal.ttf" },
  DMSans_700Bold: { uri: "https://cdn.jsdelivr.net/fontsource/fonts/dm-sans@5.2.5/latin-700-normal.ttf" }
};

export default function App() {
  const [fontsReady, setFontsReady] = useState(false);
  useEffect(() => {
    let mounted = true;
    void Font.loadAsync(DM_SANS_FONTS).catch(error => {
      reportClientError("Load DM Sans fonts", error instanceof Error ? error : new Error(String(error)));
    }).finally(() => { if (mounted) setFontsReady(true); });
    return () => { mounted = false; };
  }, []);

  useEffect(() => {
    const errorUtils = (globalThis as typeof globalThis & { ErrorUtils?: NativeErrorUtils }).ErrorUtils;
    if (errorUtils?.setGlobalHandler) {
      const previousHandler = errorUtils.getGlobalHandler?.();
      errorUtils.setGlobalHandler((error, isFatal) => {
        reportClientError(isFatal ? "Fatal React Native runtime error" : "Uncaught React Native runtime error", error);
        previousHandler?.(error, isFatal);
      });
      return () => { if (previousHandler) errorUtils.setGlobalHandler?.(previousHandler); };
    }
  }, []);

  useEffect(() => {
    const unsubscribeNetwork = NetInfo.addEventListener(state => {
      onlineManager.setOnline(Boolean(state.isConnected && state.isInternetReachable !== false));
    });
    const updateFocus = (state: string) => focusManager.setFocused(state === "active");
    updateFocus(AppState.currentState);
    const subscription = AppState.addEventListener("change", updateFocus);
    return () => { unsubscribeNetwork(); subscription.remove(); };
  }, []);

  if (!fontsReady) return <View style={{ flex: 1, alignItems: "center", justifyContent: "center", backgroundColor: "#0B0E11" }}><ActivityIndicator color="#F0B90B" /></View>;
  return (
    <FutureQueryProvider persister={nativeQueryPersister}>
      <ThemeProvider><SessionsScreen /></ThemeProvider>
    </FutureQueryProvider>
  );
}