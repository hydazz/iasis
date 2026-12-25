import { createFileRoute } from "@tanstack/react-router";

import { PageHero } from "@/components/page-hero";
import { Lead } from "@/components/page-section";
import { Stage } from "@/components/stage";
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

function WaitlistPage() {
  return (
    <PageHero
      title="Join the Waitlist"
      visual={<Stage scene="case" label={siteSettings.product} className="absolute inset-0" />}
    >
      <Lead id="waitlist-purpose">Get an email when Iasis is available.</Lead>
      <Waitlist />
    </PageHero>
  );
}
