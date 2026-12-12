// Browsers need the current build's asset URLs. Cloudflare caches each Worker version separately.
export const publicCacheHeaders = {
  "Cache-Control": "public, max-age=0, must-revalidate",
  "Cloudflare-CDN-Cache-Control":
    "public, max-age=3600, stale-while-revalidate=86400, stale-if-error=86400",
} as const;
