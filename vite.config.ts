import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

const host = process.env.TAURI_DEV_HOST;

export default defineConfig(() => ({
  plugins: [react(), tailwindcss()],
  clearScreen: false,
  server: {
    port: 47321,
    strictPort: true,
    host: host || "127.0.0.1",
    hmr: host
      ? {
          protocol: "ws",
          host,
          port: 47322,
        }
      : undefined,
    proxy: {
      "/api": {
        target: "http://127.0.0.1:47331",
        changeOrigin: true,
      },
    },
    watch: {
      ignored: ["**/src-tauri/**", "**/target/**"],
    },
  },
}));
