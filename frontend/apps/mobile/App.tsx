import { useEffect } from "react";
import { AppState } from "react-native";
import NetInfo from "@react-native-community/netinfo";
import { focusManager, onlineManager } from "@tanstack/react-query";
import { reportClientError } from "../../packages/contracts/src/errors";
import { FutureQueryProvider } from "../../packages/cache/src/QueryProvider";
import { nativeQueryPersister } from "../../packages/cache/src/persistence/nativePersister";
import { ThemeProvider } from "./theme-provider";
import SessionsScreen from "./screens/SessionsScreen";

type NativeErrorUtils = {
  getGlobalHandler?: () => ((error: Error, isFatal?: boolean) => void) | undefined;
  setGlobalHandler?: (handler: (error: Error, isFatal?: boolean) => void) => void;
};

export default function App() {
  useEffect(() => {
    const errorUtils = (globalThis as typeof globalThis & { ErrorUtils?: NativeErrorUtils }).ErrorUtils;
    if (errorUtils?.setGlobalHandler) {
      const previousHandler = errorUtils.getGlobalHandler?.();
      errorUtils.setGlobalHandler((error, isFatal) => {
        reportClientError(isFatal ? "Fatal React Native runtime error" : "Uncaught React Native runtime error", error);
        previousHandler?.(error, isFatal);
      });
      return () => {
        if (previousHandler) errorUtils.setGlobalHandler?.(previousHandler);
      };
    }
  }, []);

  useEffect(() => {
    const unsubscribeNetwork = NetInfo.addEventListener(state => {
      onlineManager.setOnline(Boolean(state.isConnected && state.isInternetReachable !== false));
    });
    const updateFocus = (state: string) => focusManager.setFocused(state === "active");
    updateFocus(AppState.currentState);
    const subscription = AppState.addEventListener("change", updateFocus);
    return () => {
      unsubscribeNetwork();
      subscription.remove();
    };
  }, []);

  return (
    <FutureQueryProvider persister={nativeQueryPersister}>
      <ThemeProvider><SessionsScreen /></ThemeProvider>
    </FutureQueryProvider>
  );
}