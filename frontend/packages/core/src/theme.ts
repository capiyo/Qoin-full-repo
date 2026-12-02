// Shared Qoin blue theme tokens for web and native clients.
export const qoinColors = {
  bgPrimary: "#0D1420",
  bgSecondary: "#0D1420",
  border: "rgba(190, 211, 240, 0.10)",
  accentCyan: "#82B7FF",
  accent: "#82B7FF",
  bullish: "#82B7FF",
  bearish: "#D9A0A0",
  warning: "#D9BD84",
  textPrimary: "#EAF2FF",
  textMuted: "#91A2B9",
  white: "#FFFFFF",
} as const;

export type QoinColorToken = keyof typeof qoinColors;

export const fonts = {
  heading: "'Manrope', sans-serif",
  body: "'DM Sans', sans-serif",
} as const;
