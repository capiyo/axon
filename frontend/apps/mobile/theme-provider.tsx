import AsyncStorage from "@react-native-async-storage/async-storage";
import { Appearance, type ColorSchemeName } from "react-native";
import { createContext, useContext, useEffect, useMemo, useState, type ReactNode } from "react";
import { getFutureTheme, type FutureTheme, type ThemeMode } from "../../packages/theme/src";
type ThemeContextValue = { mode: ThemeMode; resolvedMode: "light" | "dark"; theme: FutureTheme; setMode: (mode: ThemeMode) => void };
const ThemeContext = createContext<ThemeContextValue | null>(null);
const STORAGE_KEY = "future-theme-mode";
const normalize = (scheme: ColorSchemeName): "light" | "dark" => scheme === "light" ? "light" : "dark";
export function ThemeProvider({ children }: { children: ReactNode }) {
  const [mode, setModeState] = useState<ThemeMode>("system");
  const [systemMode, setSystemMode] = useState<"light" | "dark">(normalize(Appearance.getColorScheme()));
  useEffect(() => {
    let active = true;
    void AsyncStorage.getItem(STORAGE_KEY).then(saved => { if (active && (saved === "light" || saved === "dark" || saved === "system")) setModeState(saved); }).catch(() => undefined);
    const subscription = Appearance.addChangeListener(({ colorScheme }) => setSystemMode(normalize(colorScheme)));
    return () => { active = false; subscription.remove(); };
  }, []);
  const setMode = (next: ThemeMode) => { setModeState(next); void AsyncStorage.setItem(STORAGE_KEY, next).catch(() => undefined); };
  const resolvedMode = mode === "system" ? systemMode : mode;
  const value = useMemo(() => ({ mode, resolvedMode, theme: getFutureTheme(resolvedMode), setMode }), [mode, resolvedMode]);
  return <ThemeContext.Provider value={value}>{children}</ThemeContext.Provider>;
}
export function useFutureTheme() { const value = useContext(ThemeContext); if (!value) throw new Error("useFutureTheme must be used within ThemeProvider"); return value; }
