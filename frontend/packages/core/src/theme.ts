// Shared Qoin black-and-blue theme tokens for web and native clients.
export const qoinColors = {
  bgPrimary: "#08090B",
  bgSecondary: "#08090B",
  border: "rgba(210, 220, 235, 0.09)",
  accentCyan: "#68A9FF",
  accent: "#68A9FF",
  bullish: "#68A9FF",
  bearish: "#A6AAB2",
  warning: "#A6AAB2",
  textPrimary: "#F1F3F7",
  textMuted: "#9299A5",
  white: "#FFFFFF",
} as const;

export type QoinColorToken = keyof typeof qoinColors;

export const fonts = {
  heading: "'Manrope', sans-serif",
  body: "'DM Sans', sans-serif",
} as const;
