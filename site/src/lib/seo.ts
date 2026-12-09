import type { DetailedHTMLProps, LinkHTMLAttributes, MetaHTMLAttributes } from "react";

import { absoluteSiteUrl, siteSettings } from "@/content";

type MetaTag = DetailedHTMLProps<MetaHTMLAttributes<HTMLMetaElement>, HTMLMetaElement>;
type LinkTag = DetailedHTMLProps<LinkHTMLAttributes<HTMLLinkElement>, HTMLLinkElement>;

type SeoInput = {
  /** Page title without the site name, e.g. "Hardware". */
  title: string;
  description: string;
  /** Path with a leading slash and no trailing slash. */
  pathname: string;
  robots?: "index,follow" | "noindex,follow";
};

function withName(title: string) {
  return title.includes(siteSettings.name) ? title : `${title} | ${siteSettings.name}`;
}

export function seo({ title, description, pathname, robots }: SeoInput) {
  const url = absoluteSiteUrl(pathname);
  const fullTitle = withName(title);
  const meta: MetaTag[] = [
    { title: fullTitle },
    { name: "description", content: description },
    ...(robots ? [{ name: "robots", content: robots }] : []),
    { property: "og:title", content: fullTitle },
    { property: "og:description", content: description },
    { property: "og:url", content: url },
    { name: "twitter:title", content: fullTitle },
    { name: "twitter:description", content: description },
  ];
  const links: LinkTag[] = [{ rel: "canonical", href: url }];
  return { meta, links };
}
