/** Future's cyan-to-purple identity, shared across web, native mobile, and desktop. */
export type ThemeMode = "light" | "dark" | "system";

const brand = {
  cyan: "#22D3EE",
  sky: "#38A8F8",
  blue: "#2F6BFF",
  indigo: "#4338CA",
  violet: "#8B5CF6",
  purple: "#A855F7",
  gradient: "linear-gradient(135deg, #22D3EE, #38A8F8 22%, #2F6BFF 44%, #4338CA 64%, #8B5CF6 82%, #A855F7)",
} as const;

const semantic = {
  success: "#10B981",
  warning: "#F59E0B",
  error: "#EF4444",
  info: brand.sky,
} as const;

export const agentRoleColors = {
  supervisor: brand.blue,
  assistant: brand.sky,
  memory: brand.violet,
  context: brand.indigo,
  frontend: brand.cyan,
  design: brand.sky,
  backend: "#818CF8",
  architecture: brand.indigo,
  qaPassing: semantic.success,
  qaFailing: semantic.error,
} as const;

export const agentRoleTextColors = {
  supervisor: "#1D4ED8",
  assistant: "#0369A1",
  memory: "#6D28D9",
  context: "#3730A3",
  frontend: "#0E7490",
  design: "#0369A1",
  backend: "#4338CA",
  architecture: "#3730A3",
  qaPassing: "#047857",
  qaFailing: "#B91C1C",
} as const;

export const futureThemes = {
  light: {
    ...brand,
    effects: { shadow: "#000000", overlay: "rgba(0,0,0,0.52)" },
    color: {
      bg: "#FFFFFF",
      canvas: "#FFFFFF",
      canvasGlow: "#EFF6FF",
      accent: brand.blue,
      accentText: "#FFFFFF",
      link: brand.blue,
      danger: semantic.error,
      successText: "#047857",
      warningText: "#92400E",
      errorText: "#B91C1C",
      infoText: "#1D4ED8",
      memoryText: "#6D28D9",
      frontendText: "#0E7490",
      surface: "#FFFFFF",
      surfaceRaised: "#F4F7FC",
      surfaceInput: "#FFFFFF",
      border: "#DCE5F2",
      borderStrong: "#B9C9DF",
      text: "#16233A",
      textMuted: "#52627A",
      textSubtle: "#71829B",
      primary: brand.blue,
      primaryText: "#FFFFFF",
      selected: "#EAF3FF",
      floating: "#FFFFFF",
      assistant: brand.sky,
      memory: brand.violet,
      ...semantic,
    },
  },
  dark: {
    ...brand,
    effects: { shadow: "#000000", overlay: "rgba(0,0,0,0.52)" },
    color: {
      bg: "#0A1020",
      canvas: "#0A1020",
      canvasGlow: "#111B33",
      accent: brand.cyan,
      accentText: "#071321",
      link: brand.sky,
      danger: semantic.error,
      successText: semantic.success,
      warningText: semantic.warning,
      errorText: semantic.error,
      infoText: brand.sky,
      memoryText: "#C4B5FD",
      frontendText: "#67E8F9",
      surface: "#111A2E",
      surfaceRaised: "#17233B",
      surfaceInput: "#111A2E",
      border: "#24324B",
      borderStrong: "#354A6C",
      text: "#EDF4FF",
      textMuted: "#A7B5CE",
      textSubtle: "#7F91B0",
      primary: brand.blue,
      primaryText: "#FFFFFF",
      selected: "#172A48",
      floating: "#111A2E",
      assistant: brand.sky,
      memory: "#A78BFA",
      ...semantic,
    },
  },
} as const;

export type FutureTheme = typeof futureThemes.light | typeof futureThemes.dark;
export type FuturePalette = FutureTheme["color"];
export const futureTheme = futureThemes.light;
export const getFutureTheme = (mode: Exclude<ThemeMode, "system">): FutureTheme => futureThemes[mode];
