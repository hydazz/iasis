import { createFileRoute } from "@tanstack/react-router";

import { absoluteSiteUrl, publicRoutes } from "@/content";
import { publicCacheHeaders } from "@/lib/http-cache";

export const Route = createFileRoute("/sitemap.xml")({
  server: {
    handlers: {
      GET: () => {
        const urls = publicRoutes
          .map(
            (route) => `  <url>
    <loc>${absoluteSiteUrl(route.pathname)}</loc>
    <changefreq>${route.sitemap.changefreq}</changefreq>
    <priority>${route.sitemap.priority.toFixed(1)}</priority>
  </url>`,
          )
          .join("\n");

        return new Response(
          `<?xml version="1.0" encoding="UTF-8"?>
<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">
${urls}
</urlset>
`,
          { headers: { ...publicCacheHeaders, "Content-Type": "application/xml; charset=utf-8" } },
        );
      },
    },
  },
});
