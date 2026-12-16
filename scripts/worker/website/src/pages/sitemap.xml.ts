import type { APIRoute } from "astro";
import { locales, localPath } from "../i18n";

export const GET: APIRoute = ({ site }) => {
  const pages = ["/", "/docs", "/downloads", "/releases", "/roadmap"];
  const urls = locales.flatMap(({ prefix }) =>
    pages.map((page) => `<url><loc>${new URL(localPath(prefix, page), site)}</loc></url>`),
  );
  return new Response(
    `<?xml version="1.0" encoding="UTF-8"?>
<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">
${urls.join("\n")}
</urlset>`,
    { headers: { "Content-Type": "application/xml" } },
  );
};
