import { defineConfig } from "vitest/config";

export default defineConfig({
  clearScreen: false,
  server: {
    // tauri.conf.json names this port.
    port: 1420,
    strictPort: true,
    watch: { ignored: ["**/src-tauri/**", "**/core/**", "**/target/**"] },
  },
  test: {
    environment: "jsdom",
    include: ["src/**/*.test.ts"],
  },
});
