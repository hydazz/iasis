import { createFileRoute, Link } from "@tanstack/react-router";
import { ArrowRight } from "lucide-react";

import { GitHubIcon } from "@/components/brand-icons";
import {
  HostPlatforms,
  PortsSection,
  RestoreSection,
  Specs,
  WaitlistSection,
} from "@/components/features";
import { GuideLink } from "@/components/guide-link";
import { AppPreview } from "@/components/host-software";
import { PageHero } from "@/components/page-hero";
import { FramedSection, Lead, SplitSection } from "@/components/page-section";
import { Parts } from "@/components/parts";
import { PowerSharing } from "@/components/power-sharing";
import { PowerTimeline } from "@/components/power-timeline";
import { Stage } from "@/components/stage";
import { textLink } from "@/components/ui/button";
import { ShimmerButton } from "@/components/ui/shimmer-button";
import { Terminal } from "@/components/ui/terminal";
import { guides, siteSettings } from "@/content";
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
        visual={<Stage scene="case" label={siteSettings.product} className="absolute inset-0" />}
      >
        <Lead>
          Switch and limit power on all 5 ports, from the app or a script. Built for test benches
          and for restoring Apple devices 5 at a time.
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
      <FramedSection aria-labelledby="devices-title" className="grid md:grid-cols-2">
        <div className="site-cell flex flex-col justify-center gap-5">
          <h2 id="devices-title">Power on Every Port</h2>
          <Lead>
            See what each device negotiated, even without a USB data connection. The timeline
            follows a port's voltage through a power cycle and marks each PD contract.
          </Lead>
          <Link to="/software" className={textLink}>
            Explore Software <ArrowRight data-icon="inline-end" />
          </Link>
        </div>
        <div className="site-cell flex min-w-0 items-center border-t md:border-t-0 md:border-l">
          <AppPreview initialView="power" />
        </div>
        <div className="site-cell min-w-0 border-t md:col-span-2">
          <PowerTimeline />
        </div>
      </FramedSection>
      <PortsSection />
      <SplitSection
        aria-labelledby="script-title"
        aside={
          <div className="flex w-full flex-col gap-4">
            <Terminal title="Cycle Power on Port 3" prompt command="iasis port cycle 3" />
            <Terminal
              title="Stream Port 3 Status"
              prompt
              command="iasis port show 3 --watch --json"
            />
          </div>
        }
      >
        <h2 id="script-title">Put It in a Script</h2>
        <Lead>
          Power-cycle a board between tests with a single command. Your script can watch for the
          board to come back over USB and log its negotiated power.
        </Lead>
        <HostPlatforms />
        <div className="flex flex-wrap gap-x-6 gap-y-2">
          <GuideLink href={guides.cli}>CLI Reference</GuideLink>
          <GuideLink href={guides.api}>Local API</GuideLink>
        </div>
      </SplitSection>
      <PowerSharing />
      <RestoreSection />
      <FramedSection aria-labelledby="source-title">
        <div className="site-cell flex flex-col gap-5">
          <h2 id="source-title">Open Source</h2>
          <Lead>The hardware and software are on GitHub under the Apache 2.0 licence.</Lead>
          <div className="flex flex-wrap gap-x-6 gap-y-2">
            <GuideLink href={guides.boardFiles}>Board Files</GuideLink>
            <GuideLink href={guides.case}>Case</GuideLink>
            <GuideLink href={guides.firmware}>Firmware</GuideLink>
            <GuideLink href={guides.apps}>Apps</GuideLink>
          </div>
        </div>
        <Parts />
      </FramedSection>
      <WaitlistSection />
    </>
  );
}
