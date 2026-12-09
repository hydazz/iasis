import { createFileRoute } from "@tanstack/react-router";

import { FramedSection, PageHeader, PageSection } from "@/components/page-section";
import { ResourceLink } from "@/components/resource-link";
import { guides } from "@/content";
import { seo } from "@/lib/seo";

export const Route = createFileRoute("/docs")({
  head: () =>
    seo({
      title: "Documentation",
      description:
        "Guides for the Iasis app, command line, controls, power, firmware and local API.",
      pathname: "/docs",
    }),
  component: Docs,
});

const sections = [
  {
    name: "Using Iasis",
    links: [
      {
        title: "Operating Guide",
        body: "Restore or revive devices, choose images and set up a batch.",
        url: guides.operating,
      },
      {
        title: "USB Internet Sharing",
        body: "Share a host connection over USB.",
        url: guides.sharing,
      },
      {
        title: "Controls",
        body: "The button, port lights and screen.",
        url: `${guides.mainboard}#controls`,
      },
      {
        title: "Power and Charging",
        body: "Choose a supply for the devices you're charging.",
        url: `${guides.mainboard}#power`,
      },
    ],
  },
  {
    name: "Tools and Firmware",
    links: [
      {
        title: "Command Line",
        body: "Select ports and follow jobs in a terminal.",
        url: guides.cli,
      },
      { title: "Local API", body: "Write a client for the local agent.", url: guides.api },
      {
        title: "Diagnostic Reports",
        body: "Save USB and Power Delivery events to a log.",
        url: guides.report,
      },
      { title: "Firmware", body: "Build, update or recover IasisOS.", url: guides.firmware },
    ],
  },
  {
    name: "Build Files",
    links: [
      {
        title: "Mainboard",
        body: "Schematics, PCB layout and board exports.",
        url: guides.boardFiles,
      },
      { title: "Printed Case", body: "Case files, parts and assembly.", url: guides.case },
    ],
  },
];

function Docs() {
  return (
    <>
      <PageSection>
        <PageHeader level={1} title="Documentation" />
      </PageSection>
      {sections.map(({ name, links }) => (
        <FramedSection
          key={name}
          className="grid gap-8 px-(--site-pad) py-10 md:grid-cols-2 md:py-12"
          aria-label={name}
        >
          <h2 className="text-2xl md:text-3xl">{name}</h2>
          <ul className="border-t">
            {links.map(({ title, body, url }) => (
              <ResourceLink href={url} key={url} title={title}>
                {body}
              </ResourceLink>
            ))}
          </ul>
        </FramedSection>
      ))}
    </>
  );
}
