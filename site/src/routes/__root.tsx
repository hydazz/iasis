/// <reference types="vite/client" />

import { HeadContent, Outlet, Scripts, createRootRoute, redirect } from "@tanstack/react-router";
import type { ReactNode } from "react";

import icon from "@/assets/icon.svg";
import share from "@/assets/share.jpg";
import { NotFoundPage } from "@/components/not-found";
import { PublicLayout } from "@/components/public-layout";
import { absoluteSiteUrl, siteSettings } from "@/content";
import { publicCacheHeaders } from "@/lib/http-cache";

import appCss from "../styles.css?url";

export const Route = createRootRoute({
  headers: () => publicCacheHeaders,
  beforeLoad: ({ location }) => {
    if (location.pathname.length > 1 && location.pathname.endsWith("/")) {
      const pathname = location.pathname.replace(/\/+$/, "");
      throw redirect({ href: `${pathname}${location.searchStr}`, statusCode: 301 });
    }
  },
  head: ({ matches }) => ({
    meta: [
      { charSet: "utf-8" },
      { name: "viewport", content: "width=device-width, initial-scale=1" },
      { name: "color-scheme", content: "light dark" },
      ...(matches.some((match) => match._notFound || match.status === "notFound")
        ? [
            { title: `Page Not Found | ${siteSettings.name}` },
            { name: "description", content: "This page couldn't be found." },
            { name: "robots", content: "noindex" },
          ]
        : [
            { title: siteSettings.name },
            { name: "description", content: siteSettings.description },
          ]),
      { property: "og:site_name", content: siteSettings.name },
      { property: "og:type", content: "website" },
      { property: "og:locale", content: "en_AU" },
      { property: "og:image", content: absoluteSiteUrl(share) },
      { property: "og:image:width", content: "1200" },
      { property: "og:image:height", content: "630" },
      {
        property: "og:image:alt",
        content:
          "Iasis on a dark desk with its screen on, five green port lights and the host status light on.",
      },
      { name: "twitter:card", content: "summary_large_image" },
    ],
    links: [
      { rel: "stylesheet", href: appCss },
      { rel: "icon", type: "image/svg+xml", href: icon },
      { rel: "apple-touch-icon", href: "/apple-touch-icon.png" },
    ],
  }),
  component: RootComponent,
  notFoundComponent: NotFoundPage,
});

function RootComponent() {
  return (
    <RootDocument>
      <PublicLayout>
        <Outlet />
      </PublicLayout>
    </RootDocument>
  );
}

function RootDocument({ children }: Readonly<{ children: ReactNode }>) {
  return (
    <html lang="en-AU">
      <head>
        <HeadContent />
        <meta content="#fafafa" media="(prefers-color-scheme: light)" name="theme-color" />
        <meta content="#181818" media="(prefers-color-scheme: dark)" name="theme-color" />
      </head>
      <body>
        {children}
        <Scripts />
      </body>
    </html>
  );
}
