import { createFileRoute } from "@tanstack/react-router";
import { Plus } from "lucide-react";

import board from "@/assets/parts/board.webp";
import enclosure from "@/assets/parts/case.webp";
import display from "@/assets/parts/display.webp";
import { FramedSection, Lead } from "@/components/page-section";
import { textLink } from "@/components/ui/button";
import { Waitlist } from "@/components/waitlist";
import { siteSettings } from "@/content";
import { seo } from "@/lib/seo";

export const Route = createFileRoute("/waitlist")({
  head: () =>
    seo({
      title: "Join the Waitlist",
      description: "Get an email when Iasis is available.",
      pathname: "/waitlist",
    }),
  component: WaitlistPage,
});

const parts = [
  {
    src: board,
    label: "Mainboard",
    alt: "The Iasis mainboard, with 5 USB-C device ports along the front edge.",
  },
  {
    src: enclosure,
    label: "Case",
    alt: "The empty enclosure with an open display window and five USB-C openings.",
  },
  {
    src: display,
    label: "Screen",
    alt: "The screen module, showing each port's state and voltage.",
  },
];

function WaitlistPage() {
  return (
    <>
      <section aria-labelledby="page-title" className="site-container grid md:grid-cols-2">
        <div className="site-cell flex flex-col justify-center gap-5">
          <h1 id="page-title">Join the Waitlist</h1>
          <Lead id="waitlist-purpose">Get an email when Iasis is available.</Lead>
        </div>
        <div className="flex items-center px-(--site-pad) pb-(--site-block) md:py-(--site-block)">
          <Waitlist />
        </div>
      </section>
      <FramedSection aria-labelledby="parts-title" className="mt-0">
        <div className="flex flex-wrap items-end justify-between gap-x-8 gap-y-4 px-(--site-pad) py-10 md:py-12">
          <h2 id="parts-title">Inside the Case</h2>
          <a className={textLink} href={siteSettings.emailHref}>
            {siteSettings.email}
          </a>
        </div>
        <ul className="grid gap-px border-t bg-border md:grid-cols-3">
          {parts.map(({ src, label, alt }, index) => (
            <li key={label} className="relative bg-background">
              {index > 0 && (
                <span
                  aria-hidden="true"
                  className="absolute top-0 left-1/2 z-10 flex size-7 -translate-1/2 items-center justify-center rounded-full border bg-background text-muted-foreground md:top-1/2 md:left-0"
                >
                  <Plus className="size-3.5" />
                </span>
              )}
              <figure className="flex flex-col gap-4 p-(--site-pad) pt-10 md:pt-(--site-pad)">
                <img
                  src={src}
                  alt={alt}
                  width={1200}
                  height={750}
                  loading="lazy"
                  decoding="async"
                  className="h-auto w-full"
                />
                <figcaption className="text-sm text-muted-foreground">{label}</figcaption>
              </figure>
            </li>
          ))}
        </ul>
      </FramedSection>
    </>
  );
}
