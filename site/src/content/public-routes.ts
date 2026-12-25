import { siteSettings } from "./site";

type SitemapChangeFrequency = "weekly" | "monthly" | "yearly";

type PublicRoute = {
  pathname: string;
  sitemap: { priority: number; changefreq: SitemapChangeFrequency };
};

export const publicRoutes = [
  { pathname: "/", sitemap: { priority: 1, changefreq: "monthly" } },
  { pathname: "/hardware", sitemap: { priority: 0.8, changefreq: "monthly" } },
  { pathname: "/software", sitemap: { priority: 0.8, changefreq: "monthly" } },
  { pathname: "/apple-deployment", sitemap: { priority: 0.8, changefreq: "monthly" } },
  { pathname: "/docs", sitemap: { priority: 0.6, changefreq: "monthly" } },
  { pathname: "/waitlist", sitemap: { priority: 0.7, changefreq: "monthly" } },
  { pathname: "/notices", sitemap: { priority: 0.2, changefreq: "yearly" } },
] satisfies PublicRoute[];

export function absoluteSiteUrl(pathname: string) {
  return pathname === "/" ? siteSettings.url : `${siteSettings.url}${pathname}`;
}
