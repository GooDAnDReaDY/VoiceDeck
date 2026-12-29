import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";
import { fileURLToPath, URL } from "node:url";

// Two entry points: the main window UI and the recording overlay island.
export default defineConfig({
  plugins: [react(), tailwindcss()],
  clearScreen: false,
  server: { port: 5173, strictPort: true },
  build: {
    rollupOptions: {
      input: {
        main: fileURLToPath(new URL("./index.html", import.meta.url)),
        overlay: fileURLToPath(new URL("./overlay.html", import.meta.url)),
        translation: fileURLToPath(new URL("./translation.html", import.meta.url)),
        preview: fileURLToPath(new URL("./preview.html", import.meta.url)),
        live: fileURLToPath(new URL("./live.html", import.meta.url)),
        picker: fileURLToPath(new URL("./picker.html", import.meta.url)),
        result: fileURLToPath(new URL("./result.html", import.meta.url)),
      },
    },
  },
});
