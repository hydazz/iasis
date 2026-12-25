import { createFileRoute } from "@tanstack/react-router";

import {
  ActivationSection,
  CableSections,
  HostPlatforms,
  RestoreTimes,
  WaitlistSection,
} from "@/components/features";
import { GuideLink } from "@/components/guide-link";
import { AppPreview } from "@/components/host-software";
import { PageHero } from "@/components/page-hero";
import { Lead, SplitSection } from "@/components/page-section";
import { Tilt } from "@/components/tilt";
import { Terminal } from "@/components/ui/terminal";
import { guides } from "@/content";
import { seo } from "@/lib/seo";

export const Route = createFileRoute("/apple-deployment")({
  head: () =>
    seo({
      title: "Apple Deployment",
      description:
        "Put Macs, iPhones and iPads into DFU, restore 5 at once and get them ready to hand out.",
      pathname: "/apple-deployment",
    }),
  component: AppleDeployment,
});

function AppleDeployment() {
  return (
    <>
      <PageHero
        title="Apple Deployment"
        visual={
          <Tilt className="site-cell w-full">
            <AppPreview initialView="devices" deployment />
          </Tilt>
        }
      >
        <Lead>
          Iasis can restore 5 Apple devices at once. Bring a batch of Macs up to date, or get a
          class set of iPads ready to hand out.
        </Lead>
        <HostPlatforms />
        <GuideLink href={guides.operating}>Operating Guide</GuideLink>
      </PageHero>
      <SplitSection
        aria-labelledby="dfu-title"
        aside={<Terminal title="Enter DFU on Port 3" command="iasis dfu 3" prompt />}
      >
        <h2 id="dfu-title">DFU & Recovery</h2>
        <Lead>
          Iasis can put Apple devices into DFU without the button combinations. Lightning devices
          paired with your computer go into recovery instead.
        </Lead>
        <Lead>
          DFU and restart also work from the button on the hub, with no computer attached.
        </Lead>
        <GuideLink href={`${guides.hub}#controls`}>Hub Controls</GuideLink>
      </SplitSection>
      <SplitSection aria-labelledby="restore-title" aside={<RestoreTimes />}>
        <h2 id="restore-title">Restore 5 at Once</h2>
        <Lead>
          Pick the devices to erase. Iasis downloads the signed restore images from Apple and keeps
          them for the next batch. Need to keep the data? Choose Revive.
        </Lead>
        <GuideLink href={`${guides.operating}#restore-or-revive`}>Restore Guide</GuideLink>
      </SplitSection>
      <ActivationSection />
      <CableSections />
      <WaitlistSection />
    </>
  );
}
