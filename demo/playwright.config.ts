import { defineConfig } from "@playwright/test";

const baseURL = "http://127.0.0.1:4198/VoiceDeck/";
export default defineConfig({
  outputDir: "../node_modules/.cache/demo-tests",
  testDir: ".",
  testMatch: "studio.spec.ts",
  use: { baseURL },
  webServer: {
    cwd: "..",
    command:
      "npm run preview:demo -- --host 127.0.0.1 --port 4198 --strictPort",
    url: baseURL,
  },
});
