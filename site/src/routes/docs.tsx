import { createFileRoute } from "@tanstack/react-router";

import { FramedSection, PageHeader, PageSection } from "@/components/page-section";
import { ResourceLink } from "@/components/resource-link";
import { guides } from "@/content";
import { seo } from "@/lib/seo";

export const Route = createFileRoute("/docs")({
  head: () =>
    seo({
      title: "Documentation",
      description: "Guides and reference for Iasis.",
      pathname: "/docs",
    }),
  component: Docs,
});

const sections = [
  {
    name: "Using Iasis",
    links: [
      {
        title: "Installation",
        body: "Get the app and command line tools for your computer.",
        url: guides.install,
      },
      {
        title: "Operating Guide",
        body: "Use the desktop app to manage ports and run jobs.",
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
        url: `${guides.hub}#controls`,
      },
      {
        title: "Power",
        body: "Choose a supply and check the limits on host power.",
        url: `${guides.hub}#power`,
      },
    ],
  },
  {
    name: "Tools & Firmware",
    links: [
      {
        title: "Command Line",
        body: "Control Iasis from a terminal or script.",
        url: guides.cli,
      },
      { title: "Local API", body: "Write a client for the local agent.", url: guides.api },
      {
        title: "Diagnostic Reports",
        body: "Save USB and Power Delivery events to a log.",
        url: guides.report,
      },
      { title: "Firmware", body: "Update or recover IasisOS.", url: guides.firmware },
    ],
  },
  {
    name: "Design Files",
    links: [
      {
        title: "Board",
        body: "Schematics, PCB layout and board exports.",
        url: guides.boardFiles,
      },
      { title: "Case", body: "CAD files and dimensions.", url: guides.case },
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
