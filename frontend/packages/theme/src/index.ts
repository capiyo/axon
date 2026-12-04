/** Future brand tokens. Keep platform color values centralized in this package. */
export type ThemeMode = "light" | "dark" | "system";

const brand = {
  cyan: "#22D3EE",
  sky: "#38A8F8",
  blue: "#2E69F5",
  indigo: "#4338CA",
  violet: "#8B5CF6",
  purple: "#A855F7",
  gradient: "linear-gradient(135deg, #22D3EE, #2F6BFF 40%, #4338CA 70%, #8B5CF6)",
} as const;

const semantic = {
  success: "#10B981",
  warning: "#F59E0B",
  error: "#EF4444",
  info: brand.sky,
} as const;

export const agentRoleColors = { supervisor: "#1D4ED8", assistant: "#1D4ED8", memory: brand.violet, context: brand.violet, frontend: brand.cyan, design: brand.cyan, backend: brand.indigo, architecture: brand.indigo, qaPassing: semantic.success, qaFailing: semantic.error } as const;
export const agentRoleTextColors = { supervisor: brand.blue, assistant: brand.blue, memory: "#6D28D9", context: "#6D28D9", frontend: brand.blue, design: brand.blue, backend: brand.indigo, architecture: brand.indigo, qaPassing: "#047857", qaFailing: "#B91C1C" } as const;

export const futureThemes = {
  light: {
    ...brand,
    effects: { shadow: "#000000", overlay: "rgba(0,0,0,0.52)" },
    color: {
      bg: "#FFFFFF", canvas: "#FFFFFF", canvasGlow: "#F3F7FF", accent: "#1D4ED8", accentText: "#FFFFFF", link: "#1D4ED8", danger: semantic.error, successText: "#047857", warningText: "#92400E", errorText: "#B91C1C", infoText: brand.blue, memoryText: "#6D28D9", frontendText: brand.blue, surface: "#FFFFFF", surfaceRaised: "#F3F7FF", surfaceInput: "#FFFFFF",
      border: "#E5ECF7", borderStrong: "#C8D6EE", text: "#16345F", textMuted: "#536B91",
      textSubtle: "#7185A5", primary: brand.blue, primaryText: "#FFFFFF", selected: "#EAF1FF",
      floating: "#FFFFFF", assistant: brand.blue, memory: brand.violet, ...semantic,
    },
  },
  dark: {
    ...brand,
    effects: { shadow: "#000000", overlay: "rgba(0,0,0,0.52)" },
    color: {
      bg: "#0A0F1F", canvas: "#0A0F1F", canvasGlow: "#151F40", accent: brand.sky, accentText: "#0A0F1F", link: brand.sky, danger: semantic.error, successText: semantic.success, warningText: semantic.warning, errorText: semantic.error, infoText: brand.sky, memoryText: "#A78BFA", frontendText: brand.cyan, surface: "#111833", surfaceRaised: "#1A2347", surfaceInput: "#111833",
      border: "#27325E", borderStrong: "#3B4B82", text: "#EAF0FF", textMuted: "#9AA7CC",
      textSubtle: "#AAB6D7", primary: brand.blue, primaryText: "#FFFFFF", selected: "#202F60",
      floating: "#151F40", assistant: brand.sky, memory: brand.violet, ...semantic,
    },
  },
} as const;

export type FutureTheme = typeof futureThemes.light | typeof futureThemes.dark;
export type FuturePalette = FutureTheme["color"];
export const futureTheme = futureThemes.light;
export const getFutureTheme = (mode: Exclude<ThemeMode, "system">): FutureTheme => futureThemes[mode];
