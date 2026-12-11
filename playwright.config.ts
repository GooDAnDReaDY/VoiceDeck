import { defineConfig } from "@playwright/test";

// UI tests run the built frontend in vite preview with a mocked Tauri IPC
// layer (e2e/mock.ts): real rendering and wiring, no Windows shell needed.
export default defineConfig({
  testDir: "./e2e",
  timeout: 30_000,
  use: { baseURL: "http://127.0.0.1:4173" },
  webServer: {
    command: "npm run preview -- --port 4173 --strictPort",
    port: 4173,
    reuseExistingServer: !process.env.CI,
  },
  projects: [{ name: "chromium", use: { browserName: "chromium" } }],
});
