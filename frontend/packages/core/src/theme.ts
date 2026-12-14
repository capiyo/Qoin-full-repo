// Funspot's shared Binance-inspired Midnight design tokens.
// Semantic names are the source of truth; legacy names remain aliases for existing screens.
export const qoinColors = {
  background: "#0B0E11",
  backgroundElevated: "#0E1116",
  surface: "#181A20",
  surfaceRaised: "#1E2329",
  surfaceStrong: "#2B3139",
  border: "#2B3139",
  borderSubtle: "rgba(132,142,156,0.14)",
  primary: "#F0B90B",
  primaryHover: "#F8D12F",
  primarySoft: "rgba(240,185,11,0.12)",
  success: "#0ECB81",
  danger: "#F6465D",
  warning: "#F0A23B",
  text: "#EAECEF",
  textSecondary: "#B7BDC6",
  textMuted: "#848E9C",
  chartUp: "#0ECB81",
  chartDown: "#F6465D",
  chartGrid: "#2B3139",
  // Compatibility aliases used by current web and native components.
  bgPrimary: "#0B0E11",
  bgSecondary: "#181A20",
  surfaceMuted: "#1E2329",
  accentCyan: "#F0B90B",
  accent: "#F0B90B",
  bullish: "#0ECB81",
  bearish: "#F6465D",
  textPrimary: "#EAECEF",
  white: "#EAECEF",
} as const;

export type QoinColorToken = keyof typeof qoinColors;

export const fonts = {
  heading: "DM Sans, -apple-system, BlinkMacSystemFont, \"Segoe UI\", sans-serif",
  body: "DM Sans, -apple-system, BlinkMacSystemFont, \"Segoe UI\", sans-serif",
} as const;
