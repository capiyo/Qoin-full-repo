import React from "react";
import { createRoot } from "react-dom/client";
import App from "./App";
import { WebQoinQueryProvider } from "../../../packages/cache/src/WebQueryProvider";
import { webQoinPersister } from "../../../packages/cache/src/persistence/webPersister";
import "./styles.css";
import "./qoin-parity.css";
import "./qoin-clean-home.css";
import "./qoin-surfaces.css";
import "./qoin-fade-surfaces.css";
import "./qoin-olympiad.css";
import "./binance-midnight.css";
import "./transparent-page-cards.css";
import "./qoin-no-card-surfaces.css";
import "./qoin-theme-contract.css";
// Keep the desktop spacing overrides last so they win over the older layout stylesheets.
import "./backtest-activity.css";
import "./qoin-final-responsive-navigation.css";
import "./desktop-tight-margins.css";

const qoinDesktopRuntime = globalThis as typeof globalThis & { __TAURI_INTERNALS__?: unknown };
const qoinDesktopViewport = window.matchMedia("(min-width: 1000px)");
const syncQoinPlatform = () => {
  // Tauri always uses the desktop workspace. Browser web uses the exact same
  // workspace rules at desktop widths, while tablet/mobile retain their own layout.
  if (qoinDesktopRuntime.__TAURI_INTERNALS__ || qoinDesktopViewport.matches) {
    document.documentElement.dataset.qoinPlatform = "desktop";
  } else {
    delete document.documentElement.dataset.qoinPlatform;
  }
};
syncQoinPlatform();
qoinDesktopViewport.addEventListener("change", syncQoinPlatform);
const qoinEnv = (import.meta as ImportMeta & { env?: Record<string, string | undefined> }).env;
const qoinRuntime = globalThis as typeof globalThis & { __QOIN_API_URL?: string; __QOIN_WS_URL?: string };
qoinRuntime.__QOIN_API_URL = qoinEnv?.VITE_QOIN_API_URL;
qoinRuntime.__QOIN_WS_URL = qoinEnv?.VITE_QOIN_WS_URL;
const root = document.getElementById("root");
if (!root) throw new Error("Missing #root element");
createRoot(root).render(
  <React.StrictMode>
    <WebQoinQueryProvider persister={webQoinPersister}><App /></WebQoinQueryProvider>
  </React.StrictMode>,
);
