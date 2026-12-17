import React from "react";
import { createRoot } from "react-dom/client";
import App from "./App";
import { WebQoinQueryProvider } from "../../../packages/cache/src/WebQueryProvider";
import { webQoinPersister } from "../../../packages/cache/src/persistence/webPersister";
import "./styles.css";
import "./funspot-parity.css";
import "./qoin-clean-home.css";
import "./qoin-funspot-surfaces.css";
import "./qoin-fade-surfaces.css";
import "./qoin-olympiad.css";
import "./binance-midnight.css";
import "./transparent-page-cards.css";
import "./funspot-no-card-surfaces.css";
import "./funspot-theme-contract.css";
// Keep the transparent card contract last: remove card chrome without changing Binance theme tokens, page canvas, or controls.

const qoinDesktopRuntime = globalThis as typeof globalThis & { __TAURI_INTERNALS__?: unknown };
if (qoinDesktopRuntime.__TAURI_INTERNALS__) {
  document.documentElement.dataset.qoinPlatform = "desktop";
}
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
