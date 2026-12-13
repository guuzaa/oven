import { defineConfig } from "astro/config";
import tailwindcss from "@tailwindcss/vite";

// Astro dev and preview do not run the distribution Worker.
const site = "https://oven.paulden.site";
const proxy = {
  "^/latest$": { target: site, changeOrigin: true },
  "/dl/": { target: site, changeOrigin: true },
};

export default defineConfig({
  site,
  build: { format: "file" },
  trailingSlash: "never",
  vite: { plugins: [tailwindcss()], server: { proxy }, preview: { proxy } },
});
