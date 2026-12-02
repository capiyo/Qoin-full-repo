import { defineConfig, loadEnv } from "vite";
import react from "@vitejs/plugin-react";

export default defineConfig(({ mode }) => {
  const env = loadEnv(mode, ".", "");
  const gateway = env.QOIN_GATEWAY_URL || "http://127.0.0.1:8080";
  const paymentApi = (env.VITE_QOIN_API_URL || "https://qoin-signal-api3.onrender.com").replace(/\\/$/, "");
  return {
    plugins: [react()],
    define: { __QOIN_API_URL__: JSON.stringify(paymentApi) },
    server: {
      port: 5173,
      proxy: {
        "/api": { target: gateway, changeOrigin: true, ws: true },
        "/health": { target: gateway, changeOrigin: true },
      },
    },
  };
});
