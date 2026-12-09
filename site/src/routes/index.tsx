import { createFileRoute, Link } from "@tanstack/react-router";
import { ArrowRight } from "lucide-react";

import { GitHubIcon } from "@/components/brand-icons";
import {
  ActivationSection,
  CableSections,
  RestoreSection,
  Specs,
  WaitlistSection,
} from "@/components/features";
import { PageHero } from "@/components/page-hero";
import { Lead } from "@/components/page-section";
import { Stage } from "@/components/stage";
import { textLink } from "@/components/ui/button";
import { ShimmerButton } from "@/components/ui/shimmer-button";
import { siteSettings } from "@/content";
import { seo } from "@/lib/seo";

export const Route = createFileRoute("/")({
  head: () =>
    seo({
      title: "Iasis | Programmable USB-C Hub",
      description: siteSettings.description,
      pathname: "/",
    }),
  component: Overview,
});

function Overview() {
  return (
    <>
      <PageHero
        title="Programmable USB-C Hub"
        visual={
          <Stage
            scene="hero"
            label="Iasis with its screen on and a rainbow of lights across the 5 USB-C ports."
            className="absolute inset-0"
          />
        }
      >
        <Lead>
          Iasis was built to take the manual work out of erasing, updating and deploying Apple
          devices, but there's no reason to stop there.
        </Lead>
        <div className="flex flex-wrap items-center gap-x-6 gap-y-4">
          <ShimmerButton render={<Link to="/waitlist" />}>
            Join Waitlist <ArrowRight data-icon="inline-end" />
          </ShimmerButton>
          <a href={siteSettings.repository} className={textLink}>
            <GitHubIcon data-icon="inline-start" />
            Open Source
          </a>
        </div>
      </PageHero>
      <Specs />
      <RestoreSection />
      <ActivationSection />
      <CableSections />
      <WaitlistSection />
    </>
  );
}
