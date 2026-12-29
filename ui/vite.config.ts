import path from "node:path";
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

const host = process.env.TAURI_DEV_HOST;
const port = 3847;

export default defineConfig({
  plugins: [react(), tailwindcss()],
  resolve: {
    alias: {
      "@": path.resolve(__dirname, "./src"),
    },
  },
  assetsInclude: ["**/*.wasm"],
  clearScreen: false,
  server: {
    port,
    strictPort: true,
    host: host || "127.0.0.1",
    hmr: host
      ? { protocol: "ws", host, port: port + 1 }
      : { port: port + 1 },
    watch: {
      ignored: ["**/apps/desktop/**", "**/src-tauri/**"],
    },
    proxy: {
      "/api": "http://127.0.0.1:3921",
    },
  },
  preview: {
    port,
    strictPort: true,
    host: "127.0.0.1",
  },
});
