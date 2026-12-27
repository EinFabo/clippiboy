import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { defineConfig } from "vite";
import tailwindcss from "@tailwindcss/vite";

const at = (path) => fileURLToPath(new URL(path, import.meta.url));

/** The banner lab, by itself: the app's own build has its entry points listed
 *  (`vite.config.ts` above) and this is none of them. */
export default defineConfig({
  // The whole project, so that Tailwind finds the same colours in use as for the app.
  root: at("../.."),
  base: "./",
  plugins: [tailwindcss()],
  resolve: { alias: { "@": at("../../src") } },
  cacheDir: join(tmpdir(), "clippiboy-banner-lab"),
  server: { port: 1431, open: "/tools/banner-lab/index.html" },
  build: {
    target: "chrome111",
    outDir: join(tmpdir(), "clippiboy-banner-lab-build"),
    emptyOutDir: true,
    rollupOptions: { input: at("./index.html") },
  },
});
