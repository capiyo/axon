/** Funspot's established green identity, shared by Future on every platform. */
export type ThemeMode = "light" | "dark" | "system";
const brand = {
  cyan: "#9DE4B0", sky: "#34D399", blue: "#10B981", indigo: "#059669",
  violet: "#2F855A", purple: "#244B33",
  gradient: "linear-gradient(135deg, #10B981, #34D399 42%, #9DE4B0)",
} as const;
const semantic = { success: "#10B981", warning: "#F59E0B", error: "#EF4444", info: brand.sky } as const;
export const agentRoleColors = { supervisor: "#059669", assistant: "#059669", memory: "#2F855A", context: "#2F855A", frontend: "#34D399", design: "#34D399", backend: "#047857", architecture: "#047857", qaPassing: semantic.success, qaFailing: semantic.error } as const;
export const agentRoleTextColors = { supervisor: "#047857", assistant: "#047857", memory: "#276749", context: "#276749", frontend: "#047857", design: "#047857", backend: "#065F46", architecture: "#065F46", qaPassing: "#047857", qaFailing: "#B91C1C" } as const;
export const futureThemes = {
  light: { ...brand, effects: { shadow: "#000000", overlay: "rgba(0,0,0,0.52)" }, color: {
    bg: "#FFFFFF", canvas: "#FFFFFF", canvasGlow: "#F0F7F1", accent: "#047857", accentText: "#FFFFFF", link: "#047857", danger: semantic.error, successText: "#047857", warningText: "#92400E", errorText: "#B91C1C", infoText: "#047857", memoryText: "#276749", frontendText: "#047857", surface: "#FFFFFF", surfaceRaised: "#F0F7F1", surfaceInput: "#FFFFFF",
    border: "#DDE9DF", borderStrong: "#B9D2BF", text: "#173A28", textMuted: "#587563", textSubtle: "#789181", primary: "#059669", primaryText: "#FFFFFF", selected: "#E2F2E6", floating: "#FFFFFF", assistant: "#059669", memory: "#2F855A", ...semantic,
  } },
  dark: { ...brand, effects: { shadow: "#000000", overlay: "rgba(0,0,0,0.52)" }, color: {
    bg: "#0E1612", canvas: "#0E1612", canvasGlow: "#14231B", accent: "#9DE4B0", accentText: "#0E1612", link: "#9DE4B0", danger: semantic.error, successText: semantic.success, warningText: semantic.warning, errorText: semantic.error, infoText: "#34D399", memoryText: "#9DE4B0", frontendText: "#9DE4B0", surface: "#14231B", surfaceRaised: "#1C3325", surfaceInput: "#14231B",
    border: "#244B33", borderStrong: "#37694B", text: "#EAF7EE", textMuted: "#AFC5B5", textSubtle: "#9DE4B0", primary: "#10B981", primaryText: "#FFFFFF", selected: "rgba(16,185,129,0.16)", floating: "#14231B", assistant: "#34D399", memory: "#9DE4B0", ...semantic,
  } },
} as const;
export type FutureTheme = typeof futureThemes.light | typeof futureThemes.dark;
export type FuturePalette = FutureTheme["color"];
export const futureTheme = futureThemes.light;
export const getFutureTheme = (mode: Exclude<ThemeMode, "system">): FutureTheme => futureThemes[mode];
