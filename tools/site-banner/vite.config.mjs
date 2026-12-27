import { fileURLToPath } from "node:url";
import { defineConfig, transformWithEsbuild } from "vite";

const at = (path) => fileURLToPath(new URL(path, import.meta.url));

/** What of the app's CSS is meant for its window and not for a page. */
const forThePage = {
  name: "for-the-page",
  enforce: "pre",
  transform(code, id) {
    const swap = (from, to) => {
      if (!from.test(code)) this.error(`${id}: ${from} is not in there any more`);
      code = code.replace(from, to);
    };
    // The overlay's page is see-through and does not scroll.
    if (id.endsWith("overlay.css")) swap(/html,\s*body,\s*#root\s*\{[^}]*\}/, "");
    // Tailwind's word for the tokens; the page has no Tailwind.
    else if (id.endsWith("tokens.css")) swap(/@theme\s*\{/, ":root {");
    else return;
    return { code, map: null };
  },
};

/** Vite leaves the spaces in a library in ES format. */
const small = {
  name: "small",
  enforce: "post",
  async generateBundle(_, bundle) {
    for (const file of Object.values(bundle)) {
      if (file.type === "chunk") file.code = (await transformWithEsbuild(file.code, file.fileName, { minify: true })).code;
    }
  },
};

/** The banner of the website's demo, written into `site/`. */
export default defineConfig({
  root: at("."),
  publicDir: false,
  plugins: [forThePage, small],
  resolve: {
    alias: [
      { find: "@/lib/ipc", replacement: at("./ipc.ts") },
      { find: "@", replacement: at("../../src") },
    ],
  },
  build: {
    target: "es2022",
    outDir: at("../../site"),
    emptyOutDir: false,
    lib: { entry: at("./banner.ts"), formats: ["es"], fileName: () => "banner.js", cssFileName: "banner" },
  },
});
