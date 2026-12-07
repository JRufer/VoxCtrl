// Vite config for the overlay capture harness (see capture.py). Not named
// vite.config.ts on purpose: svelte-check would try to load it as the app's.
//
// Serves index.html in this folder, which mounts one built-in overlay
// component on a fixed backdrop. The Tauri APIs are swapped for small fakes
// so the components run in an ordinary browser: no backend, no window.
import { defineConfig } from "vite";
import { svelte } from "@sveltejs/vite-plugin-svelte";
import tailwindcss from "@tailwindcss/vite";
import { fileURLToPath } from "node:url";

const here = (p: string) => fileURLToPath(new URL(p, import.meta.url));

export default defineConfig({
  root: here("."),
  plugins: [tailwindcss(), svelte({ configFile: here("../../svelte.config.js") })],
  resolve: {
    alias: {
      "@tauri-apps/api/event": here("./fake-tauri-event.ts"),
      "@tauri-apps/api/core": here("./fake-tauri-core.ts"),
    },
  },
  server: { port: 5199, strictPort: true },
  clearScreen: false,
});
