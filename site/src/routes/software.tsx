import { createFileRoute } from "@tanstack/react-router";
import { useRef } from "react";

import { GuideLink } from "@/components/guide-link";
import { HostMock } from "@/components/host-software";
import { PageHero } from "@/components/page-hero";
import { FramedSection, Lead, SplitSection } from "@/components/page-section";
import { Stage } from "@/components/stage";
import { Tilt } from "@/components/tilt";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import { Terminal } from "@/components/ui/terminal";
import { guides } from "@/content";
import { seo } from "@/lib/seo";

export const Route = createFileRoute("/software")({
  head: () =>
    seo({
      title: "Software",
      description: "A menu bar app for macOS, a CLI for macOS, Windows and Linux, and a local API.",
      pathname: "/software",
    }),
  component: Software,
});

const installs = [
  {
    name: "macOS",
    href: guides.mac,
    software: "Menu bar app and CLI for Apple silicon, macOS 26 or later",
  },
  { name: "Windows", href: guides.windows, software: "CLI, x64 MSI" },
  {
    name: "Linux",
    href: guides.linux,
    software: "CLI, Debian 13 or Ubuntu 26.04, amd64 or arm64",
  },
];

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
          label="The 6 lights on Iasis dim together."
          className="aspect-[4/3] w-full md:aspect-auto md:min-h-[26rem]"
        />
      }
    >
      <h2 id="api-title">Local API</h2>
      <Lead>
        The app and CLI talk to a local agent. Your script can use the same socket. Here's the
        request to turn the lights down to 25%.
      </Lead>
      <GuideLink href={guides.api}>API Reference</GuideLink>
      <Terminal
        ref={request}
        title="Set Brightness to 25%"
        command={`{"op":"brightness","hub":"80000000a515000f","percent":25}`}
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
            <HostMock />
          </Tilt>
        }
      >
        <Lead>
          Select devices in the Mac app to restore or revive them. Click a port to see how far it's
          got. Use the command line on Windows or Linux.
        </Lead>
        <GuideLink href={guides.operating}>Operating Guide</GuideLink>
      </PageHero>
      <SplitSection
        aria-labelledby="cli-title"
        aside={
          <Terminal
            title="Restore and Shut Down"
            command="iasis restore 3,5 --latest --shutdown-macs on"
            prompt
            output={"Iasis 3  Job 12  Restored\nIasis 5  Job 13  Restored\n2 succeeded"}
            className="max-w-none"
          />
        }
      >
        <h2 id="cli-title">Command Line</h2>
        <Lead>
          Restore the Macs on ports 3 and 5 to the latest signed release, then shut them down. The
          CLI lists the devices and asks before erasing them.
        </Lead>
        <GuideLink href={guides.cli}>CLI Reference</GuideLink>
      </SplitSection>
      <ApiSection />
      <FramedSection aria-labelledby="install-title">
        <h2 id="install-title" className="px-(--site-pad) py-10 md:py-12">
          Install
        </h2>
        <div className="border-t px-(--site-pad) pb-4">
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>Host</TableHead>
                <TableHead>Software</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {installs.map(({ name, href, software }) => (
                <TableRow key={name}>
                  <TableHead scope="row" className="font-normal">
                    <GuideLink href={href}>{name}</GuideLink>
                  </TableHead>
                  <TableCell className="whitespace-normal text-muted-foreground">
                    {software}
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </div>
      </FramedSection>
    </>
  );
}
