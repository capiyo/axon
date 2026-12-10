/** Funspot stadium palette, shared across Future web, mobile, and Tauri. */
export type ThemeMode = "light" | "dark" | "system";

const brand = {
  // Retain Future's logo gradient as brand artwork only; interface actions use Funspot green.
  cyan: "#22D3EE",
  sky: "#38A8F8",
  blue: "#2F6BFF",
  indigo: "#4338CA",
  violet: "#8B5CF6",
  purple: "#A855F7",
  gradient: "linear-gradient(135deg, #22D3EE, #38A8F8 22%, #2F6BFF 44%, #4338CA 64%, #8B5CF6 82%, #A855F7)",
} as const;

const semantic = {
  success: "#7DF162",
  warning: "#F9AD26",
  error: "#FF3D42",
  info: "#89968D",
} as const;

export const agentRoleColors = {
  supervisor: "#7DF162",
  assistant: "#89968D",
  memory: "#F9AD26",
  context: "#89968D",
  frontend: "#7DF162",
  design: "#89968D",
  backend: "#89968D",
  architecture: "#F9AD26",
  qaPassing: "#7DF162",
  qaFailing: "#FF3D42",
} as const;

export const agentRoleTextColors = {
  supervisor: "#061308",
  assistant: "#E0E6E1",
  memory: "#F9AD26",
  context: "#E0E6E1",
  frontend: "#061308",
  design: "#E0E6E1",
  backend: "#E0E6E1",
  architecture: "#F9AD26",
  qaPassing: "#061308",
  qaFailing: "#FF3D42",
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
      bg: "#0E1612",
      canvas: "#0E1612",
      canvasGlow: "#0E1612",
      accent: "#7DF162",
      accentText: "#061308",
      link: "#7DF162",
      danger: "#FF3D42",
      successText: "#7DF162",
      warningText: "#F9AD26",
      errorText: "#FF3D42",
      infoText: "#89968D",
      memoryText: "#F9AD26",
      frontendText: "#7DF162",
      surface: "#0E1612",
      surfaceRaised: "#0E1612",
      surfaceInput: "#161F1A",
      border: "rgba(255,255,255,0.045)",
      borderStrong: "rgba(255,255,255,0.12)",
      text: "#EDF4EE",
      textMuted: "#E0E6E1",
      textSubtle: "#89968D",
      primary: "#7DF162",
      primaryText: "#061308",
      selected: "#1A3218",
      floating: "#0E1612",
      assistant: "#89968D",
      memory: "#F9AD26",
      ...semantic,
    },
  },
} as const;

export type FutureTheme = typeof futureThemes.light | typeof futureThemes.dark;
export type FuturePalette = FutureTheme["color"];
export const futureTheme = futureThemes.light;
export const getFutureTheme = (mode: Exclude<ThemeMode, "system">): FutureTheme => futureThemes[mode];
