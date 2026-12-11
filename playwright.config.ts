import { defineConfig } from "@playwright/test";

// UI tests run the built frontend in vite preview with a mocked Tauri IPC
// layer (e2e/mock.ts): real rendering and wiring, no Windows shell needed.
// The host is pinned to 127.0.0.1 so the readiness check cannot hit the
// IPv6 localhost binding instead of the IPv4 one (CI runners differ).
export default defineConfig({
  testDir: "./e2e",
  timeout: 30_000,
  use: { baseURL: "http://127.0.0.1:4173" },
  webServer: {
    command: "npm run preview -- --host 127.0.0.1 --port 4173 --strictPort",
    url: "http://127.0.0.1:4173",
    port: 4173,
    reuseExistingServer: !process.env.CI,
  },
  projects: [{ name: "chromium", use: { browserName: "chromium" } }],
});
