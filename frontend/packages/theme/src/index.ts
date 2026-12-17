/** Funspot Binance Midnight palette, shared across Future web, mobile, and Tauri. */
export type ThemeMode = "light" | "dark" | "system";

const brand = {
  // Retain Future's logo gradient as brand artwork only; interface actions use Funspot yellow.
  cyan: "#22D3EE",
  sky: "#38A8F8",
  blue: "#2F6BFF",
  indigo: "#4338CA",
  violet: "#8B5CF6",
  purple: "#A855F7",
  gradient: "linear-gradient(135deg, #22D3EE, #38A8F8 22%, #2F6BFF 44%, #4338CA 64%, #8B5CF6 82%, #A855F7)",
} as const;

const semantic = {
  success: "#0ECB81",
  warning: "#F0A23B",
  error: "#F6465D",
  info: "#848E9C",
} as const;

export const agentRoleColors = {
  supervisor: "#F0B90B",
  assistant: "#B7BDC6",
  memory: "#F0A23B",
  context: "#848E9C",
  frontend: "#0ECB81",
  design: "#B7BDC6",
  backend: "#848E9C",
  architecture: "#F0A23B",
  qaPassing: "#0ECB81",
  qaFailing: "#F6465D",
} as const;

export const agentRoleTextColors = {
  supervisor: "#0B0E11",
  assistant: "#EAECEF",
  memory: "#0B0E11",
  context: "#EAECEF",
  frontend: "#0B0E11",
  design: "#EAECEF",
  backend: "#EAECEF",
  architecture: "#0B0E11",
  qaPassing: "#0B0E11",
  qaFailing: "#EAECEF",
} as const;

export const futureThemes = {
  light: {
    ...brand,
    effects: { shadow: "#143024", overlay: "rgba(0,0,0,0.44)" },
    color: {
      bg: "#FFFFFF",
      canvas: "#FFFFFF",
      canvasGlow: "#F5F8FA",
      accent: "#1F551F",
      accentText: "#FFFFFF",
      link: "#1F551F",
      danger: "#D93025",
      successText: "#1F551F",
      warningText: "#926900",
      errorText: "#D93025",
      infoText: "#557D55",
      memoryText: "#926900",
      frontendText: "#1F551F",
      surface: "#FFFFFF",
      surfaceRaised: "#FFFFFF",
      surfaceInput: "#FFFFFF",
      border: "#DDEADE",
      borderStrong: "#BFD9C0",
      text: "#162B16",
      textMuted: "#557D55",
      textSubtle: "#96B096",
      primary: "#1F551F",
      primaryText: "#FFFFFF",
      selected: "#E3EFE3",
      floating: "#FFFFFF",
      assistant: "#557D55",
      memory: "#C79000",
      ...semantic,
    },
  },
  dark: {
    ...brand,
    effects: { shadow: "#000000", overlay: "rgba(0,0,0,0.52)" },
    color: {
      bg: "#0B0E11",
      canvas: "#0B0E11",
      canvasGlow: "#0B0E11",
      accent: "#F0B90B",
      accentText: "#0B0E11",
      link: "#F0B90B",
      danger: "#F6465D",
      successText: "#0ECB81",
      warningText: "#F0A23B",
      errorText: "#F6465D",
      infoText: "#848E9C",
      memoryText: "#F0A23B",
      frontendText: "#0ECB81",
      surface: "#181A20",
      surfaceRaised: "#1E2329",
      surfaceInput: "#0E1116",
      border: "#2B3139",
      borderStrong: "#2B3139",
      text: "#EAECEF",
      textMuted: "#B7BDC6",
      textSubtle: "#848E9C",
      primary: "#F0B90B",
      primaryText: "#0B0E11",
      selected: "rgba(240,185,11,0.12)",
      floating: "#181A20",
      assistant: "#B7BDC6",
      memory: "#F0A23B",
      ...semantic,
    },
  },
} as const;

export type FutureTheme = typeof futureThemes.light | typeof futureThemes.dark;
export type FuturePalette = FutureTheme["color"];
export const futureTheme = futureThemes.dark;
export const getFutureTheme = (mode: Exclude<ThemeMode, "system">): FutureTheme => futureThemes[mode];
