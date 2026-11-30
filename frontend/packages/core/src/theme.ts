// Shared Qoin brand tokens for web and native clients.
export const qoinColors = {
  bgPrimary: "#0E1612",
  bgSecondary: "#14231B",
  border: "#244B33",
  accentCyan: "#9DE4B0",
  accent: "#9DE4B0",
  bullish: "#9DE4B0",
  bearish: "#D9A0A0",
  warning: "#D9BD84",
  textPrimary: "#EDF5EF",
  textMuted: "#9AADA0",
  white: "#FFFFFF",
} as const;

export type QoinColorToken = keyof typeof qoinColors;

export const fonts = {
  heading: "'Manrope', sans-serif",
  body: "'DM Sans', sans-serif",
} as const;
