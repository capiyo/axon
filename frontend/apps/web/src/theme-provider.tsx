import { createContext, useContext, useEffect, useMemo, useState, type ReactNode } from "react";
import { getFutureTheme, type FutureTheme, type ThemeMode } from "../../../packages/theme/src";
type ThemeContextValue = { mode: ThemeMode; resolvedMode: "light" | "dark"; theme: FutureTheme; setMode: (mode: ThemeMode) => void };
const ThemeContext = createContext<ThemeContextValue | null>(null);
const STORAGE_KEY = "future-theme-mode";
export function ThemeProvider({ children }: { children: ReactNode }) {
  const [mode, setModeState] = useState<ThemeMode>("system");
  const [systemMode, setSystemMode] = useState<"light" | "dark">(() => typeof window !== "undefined" && window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light");
  useEffect(() => {
    try { const saved = window.localStorage.getItem(STORAGE_KEY); if (saved === "light" || saved === "dark" || saved === "system") setModeState(saved); } catch { /* Restricted webview storage. */ }
    const query = window.matchMedia("(prefers-color-scheme: dark)");
    const update = () => setSystemMode(query.matches ? "dark" : "light");
    query.addEventListener?.("change", update);
    return () => query.removeEventListener?.("change", update);
  }, []);
  const setMode = (next: ThemeMode) => { setModeState(next); try { window.localStorage.setItem(STORAGE_KEY, next); } catch { /* Keep the in-memory selection. */ } };
  const resolvedMode = mode === "system" ? systemMode : mode;
  useEffect(() => { document.documentElement.dataset.theme = resolvedMode; }, [resolvedMode]);
  const value = useMemo(() => ({ mode, resolvedMode, theme: getFutureTheme(resolvedMode), setMode }), [mode, resolvedMode]);
  return <ThemeContext.Provider value={value}>{children}</ThemeContext.Provider>;
}
export function useFutureTheme() { const value = useContext(ThemeContext); if (!value) throw new Error("useFutureTheme must be used within ThemeProvider"); return value; }
export function ThemeToggle() {
  const { mode, setMode } = useFutureTheme();
  const next = mode === "system" ? "dark" : mode === "dark" ? "light" : "system";
  const label = mode === "system" ? "System theme" : mode === "dark" ? "Dark theme" : "Light theme";
  return <button type="button" className="future-theme-toggle" aria-label={`Theme: ${label}. Switch to ${next}.`} title={`Theme: ${label} · next: ${next}`} onClick={() => setMode(next)}><span aria-hidden="true">{mode === "system" ? "◐" : mode === "dark" ? "☾" : "☀"}</span><span>{label}</span></button>;
}