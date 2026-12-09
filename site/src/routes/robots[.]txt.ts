import { createFileRoute } from "@tanstack/react-router";

import { absoluteSiteUrl, siteSettings } from "@/content";
import { publicCacheHeaders } from "@/lib/http-cache";

const productionHost = new URL(siteSettings.url).host;

export const Route = createFileRoute("/robots.txt")({
  server: {
    handlers: {
      GET: ({ request }) => {
        // Preview hosts serve the same pages with production canonicals.
        const crawlable = new URL(request.url).host === productionHost;
        const body = crawlable
          ? `User-agent: *\nAllow: /\n\nSitemap: ${absoluteSiteUrl("/sitemap.xml")}\n`
          : "User-agent: *\nDisallow: /\n";
        return new Response(body, {
          headers: { ...publicCacheHeaders, "Content-Type": "text/plain; charset=utf-8" },
        });
      },
    },
  },
});
