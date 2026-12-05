import { useEffect } from "react";
import { reportClientError } from "../../packages/contracts/src/errors";
import { ThemeProvider } from "./theme-provider";
import SessionsScreen from "./screens/SessionsScreen";

type NativeErrorUtils = {
  getGlobalHandler?: () => ((error: Error, isFatal?: boolean) => void) | undefined;
  setGlobalHandler?: (handler: (error: Error, isFatal?: boolean) => void) => void;
};

export default function App() {
  useEffect(() => {
    const errorUtils = (globalThis as typeof globalThis & { ErrorUtils?: NativeErrorUtils }).ErrorUtils;
    if (!errorUtils?.setGlobalHandler) return;
    const previousHandler = errorUtils.getGlobalHandler?.();
    errorUtils.setGlobalHandler((error, isFatal) => {
      reportClientError(isFatal ? "Fatal React Native runtime error" : "Uncaught React Native runtime error", error);
      previousHandler?.(error, isFatal);
    });
    return () => {
      if (previousHandler) errorUtils.setGlobalHandler?.(previousHandler);
    };
  }, []);

  return <ThemeProvider><SessionsScreen /></ThemeProvider>;
}
