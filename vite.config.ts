/// <reference types="vitest/config" />
import { resolve } from "node:path";
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

const root = import.meta.dirname;

// Each window is its own page. `pnpm dev` serves them all; the root index links to them.
const pages = {
  index: resolve(root, "index.html"),
  overlay: resolve(root, "src/windows/overlay/index.html"),
  settings: resolve(root, "src/windows/settings/index.html"),
  library: resolve(root, "src/windows/library/index.html"),
  onboarding: resolve(root, "src/windows/onboarding/index.html"),
};

export default defineConfig({
  plugins: [react(), tailwindcss()],
  resolve: {
    alias: { "@": resolve(root, "src") },
  },
  // Tauri expects a fixed port and fails if it's taken.
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    watch: { ignored: ["**/src-tauri/**", "**/target/**", "**/crates/**"] },
  },
  envPrefix: ["VITE_", "TAURI_ENV_"],
  // ES module workers keep a worker's dynamic imports as separate lazy chunks (the overlay's
  // highlight worker loads each code grammar on first use). WebView2 supports module workers.
  worker: { format: "es" },
  build: {
    target: "es2022",
    sourcemap: false,
    rollupOptions: { input: pages },
  },
  test: {
    environment: "jsdom",
    globals: false,
    setupFiles: ["src/test/setup.ts"],
    include: ["src/**/*.test.{ts,tsx}"],
  },
});
