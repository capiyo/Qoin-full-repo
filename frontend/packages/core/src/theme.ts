// Shared Binance-inspired Midnight Black tokens for Funspot web, desktop and native clients.
export const qoinColors = {
  bgPrimary: "#0B0E11",
  bgSecondary: "#181A20",
  surface: "#181A20",
  surfaceMuted: "#1E2329",
  border: "#2B3139",
  accentCyan: "#F0B90B",
  accent: "#F0B90B",
  bullish: "#0ECB81",
  bearish: "#F6465D",
  warning: "#F0A23B",
  textPrimary: "#EAECEF",
  textMuted: "#848E9C",
  white: "#EAECEF",
} as const;

export type QoinColorToken = keyof typeof qoinColors;

export const fonts = {
  heading: "Inter, -apple-system, BlinkMacSystemFont, \"Segoe UI\", sans-serif",
  body: "Inter, -apple-system, BlinkMacSystemFont, \"Segoe UI\", sans-serif",
} as const;
