import { useEffect, useState } from "react";
import { AppState } from "react-native";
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
  DMSans_400Regular: require("./assets/fonts/DMSans_400Regular.ttf"),
  DMSans_500Medium: require("./assets/fonts/DMSans_500Medium.ttf"),
  DMSans_700Bold: require("./assets/fonts/DMSans_700Bold.ttf")
};

export default function App() {
  const [, setFontsReady] = useState(false);
  useEffect(() => {
    void Font.loadAsync(DM_SANS_FONTS).then(() => {
      setFontsReady(true);
    }).catch(error => {
      reportClientError("Load DM Sans fonts", error instanceof Error ? error : new Error(String(error)));
      setFontsReady(false);
    });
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

  return (
    <FutureQueryProvider persister={nativeQueryPersister} synchronousHydration>
      <ThemeProvider><SessionsScreen /></ThemeProvider>
    </FutureQueryProvider>
  );
}