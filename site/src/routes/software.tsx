import { createFileRoute } from "@tanstack/react-router";
import { ArrowUpRight } from "lucide-react";
import { useRef } from "react";

import { platformIcons } from "@/components/brand-icons";
import { GuideLink } from "@/components/guide-link";
import { AppPreview } from "@/components/host-software";
import { PageHero } from "@/components/page-hero";
import { FramedSection, Lead, SplitSection } from "@/components/page-section";
import { PowerTimeline } from "@/components/power-timeline";
import { Stage } from "@/components/stage";
import { Tilt } from "@/components/tilt";
import { Terminal } from "@/components/ui/terminal";
import { guides } from "@/content";
import { seo } from "@/lib/seo";

export const Route = createFileRoute("/software")({
  head: () =>
    seo({
      title: "Software",
      description:
        "Check the USB speed and power agreement of each device from the desktop app or your own scripts.",
      pathname: "/software",
    }),
  component: Software,
});

const installs = [
  { name: "macOS", href: guides.mac, detail: "Apple silicon, macOS 26 or later" },
  { name: "Windows", href: guides.windows, detail: "x64 installer" },
  { name: "Linux", href: guides.linux, detail: "Debian 13 or Ubuntu 26.04" },
] as const;

function ApiSection() {
  const request = useRef<HTMLElement>(null);
  return (
    <SplitSection
      aria-labelledby="api-title"
      bleed
      aside={
        <Stage
          scene="lights"
          cue={request}
          className="aspect-[4/3] w-full md:aspect-auto md:min-h-[26rem]"
        />
      }
    >
      <h2 id="api-title">Local API</h2>
      <Lead>
        The app and CLI talk to a local agent. Your software can use the same socket and send one
        JSON request per line.
      </Lead>
      <GuideLink href={guides.api}>API Reference</GuideLink>
      <Terminal
        ref={request}
        title="Set Brightness to 25%"
        command={`{"op":"brightness","hub":"80000000A515000F","percent":25}`}
        output={`"ok"`}
        outputLabel="Reply"
      />
    </SplitSection>
  );
}

function Software() {
  return (
    <>
      <PageHero
        title="Iasis Software"
        visual={
          <Tilt className="site-cell w-full">
            <AppPreview initialView="devices" />
          </Tilt>
        }
      >
        <Lead>
          Select a port in Devices to see what's connected. Switch to Power to check its agreement,
          set a limit or turn the port into a power supply.
        </Lead>
        <GuideLink href={guides.operating}>Operating Guide</GuideLink>
      </PageHero>
      <SplitSection aria-labelledby="timeline-title" aside={<PowerTimeline />}>
        <h2 id="timeline-title">Power Timeline</h2>
        <Lead>
          Record a port's voltage for up to an hour. PD contracts, USB events and faults are marked
          on the trace, and the recording exports as CSV.
        </Lead>
      </SplitSection>
      <SplitSection
        aria-labelledby="cli-title"
        aside={
          <Terminal
            title="Watch Port 3"
            command="iasis port show 3 -v --watch"
            prompt
            className="max-w-none"
          />
        }
      >
        <h2 id="cli-title">Command Line</h2>
        <Lead>
          Watch a port's voltage and PD agreement. Add <code>--json</code> to log the readings
          alongside your test results.
        </Lead>
        <GuideLink href={guides.cli}>CLI Reference</GuideLink>
      </SplitSection>
      <ApiSection />
      <FramedSection aria-labelledby="install-title">
        <div className="flex flex-col gap-3 px-(--site-pad) py-10 md:py-12">
          <h2 id="install-title">Install</h2>
          <Lead>The desktop app comes with the CLI and local agent.</Lead>
        </div>
        <ul className="grid gap-px border-t bg-border md:grid-cols-3">
          {installs.map(({ name, href, detail }) => {
            const Icon = platformIcons[name];
            return (
              <li key={name} className="bg-background">
                <a
                  href={href}
                  className="group flex h-full flex-col gap-8 px-(--site-pad) py-8 hover:bg-accent/50"
                >
                  <span className="flex items-center justify-between">
                    <Icon className="size-6" />
                    <ArrowUpRight aria-hidden="true" className="size-4 text-muted-foreground" />
                  </span>
                  <span className="flex flex-col gap-1">
                    <span className="font-medium underline-offset-4 group-hover:underline">
                      {name}
                    </span>
                    <span className="text-sm text-muted-foreground">{detail}</span>
                  </span>
                </a>
              </li>
            );
          })}
        </ul>
      </FramedSection>
    </>
  );
}
