// Shared Qoin light theme tokens for web, desktop and native clients.
export const qoinColors = {
  bgPrimary: "#FFFFFF",
  bgSecondary: "#F7F9FC",
  surface: "#FFFFFF",
  surfaceMuted: "#F4F6FA",
  border: "#E5EAF2",
  accentCyan: "#2563EB",
  accent: "#2563EB",
  bullish: "#2563EB",
  bearish: "#64748B",
  warning: "#94A3B8",
  textPrimary: "#1D4ED8",
  textMuted: "#7B8494",
  white: "#FFFFFF",
} as const;

export type QoinColorToken = keyof typeof qoinColors;

export const fonts = {
  heading: "'Manrope', sans-serif",
  body: "'DM Sans', sans-serif",
} as const;
