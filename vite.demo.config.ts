import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

// Static GitHub Pages demo: real Studio UI with a stateful mock IPC layer.
export default defineConfig({
  plugins: [react(), tailwindcss()],
  clearScreen: false,
  root: "demo",
  base: "/VoiceDeck/",
  build: {
    outDir: "../pages-dist",
    emptyOutDir: true,
  },
});
