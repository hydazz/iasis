import { createFileRoute } from "@tanstack/react-router";

import { FramedSection, PageHeader, PageSection } from "@/components/page-section";
import { ResourceLink } from "@/components/resource-link";
import { guides } from "@/content";
import { seo } from "@/lib/seo";

export const Route = createFileRoute("/notices")({
  head: () =>
    seo({
      title: "Notices",
      description: "Licences and trademarks for Iasis and the software and assets this site uses.",
      pathname: "/notices",
    }),
  component: Notices,
});

const licences = [
  { label: "Iasis", detail: "Apache License 2.0", href: guides.license },
  {
    label: "Models and Pictures",
    detail: "Component sources and licences",
    href: "/licenses/hub-model.txt",
  },
  {
    label: "Geist and Geist Mono",
    detail: "SIL Open Font License 1.1",
    href: "/licenses/geist.txt",
  },
  { label: "shadcn/ui", detail: "MIT License", href: "/licenses/shadcn.txt" },
  { label: "Magic UI", detail: "MIT License", href: "/licenses/magic-ui.txt" },
];

function Notices() {
  return (
    <>
      <PageSection>
        <PageHeader level={1} title="Notices">
          Iasis is licensed under Apache 2.0.
        </PageHeader>
      </PageSection>
      <FramedSection
        aria-labelledby="credit-title"
        className="grid gap-8 px-(--site-pad) py-10 md:grid-cols-2 md:py-12"
      >
        <h2 id="credit-title" className="text-2xl md:text-3xl">
          Project Credit
        </h2>
        <p className="max-w-prose leading-relaxed text-muted-foreground [&>a]:text-foreground [&>a]:underline [&>a]:underline-offset-4">
          <a href="https://github.com/fcjr/restorekit">RestoreKit</a> provides the restore engine.
          Its dongle schematics showed how to put a device into DFU over USB-C.
        </p>
      </FramedSection>
      <FramedSection
        aria-labelledby="licences-title"
        className="grid gap-8 px-(--site-pad) py-10 md:grid-cols-2 md:py-12"
      >
        <h2 id="licences-title" className="text-2xl md:text-3xl">
          Licences
        </h2>
        <ul className="border-t">
          {licences.map(({ label, detail, href }) => (
            <ResourceLink key={href} href={href} title={label}>
              {detail}
            </ResourceLink>
          ))}
          {import.meta.env.PROD && (
            <ResourceLink href="/licenses/dependencies.txt" title="Bundled Software">
              Third-party library licences.
            </ResourceLink>
          )}
        </ul>
      </FramedSection>
      <FramedSection
        aria-labelledby="trademarks-title"
        className="grid gap-8 px-(--site-pad) py-10 md:grid-cols-2 md:py-12"
      >
        <h2 id="trademarks-title" className="text-2xl md:text-3xl">
          Trademarks
        </h2>
        <div className="flex max-w-prose flex-col gap-3 text-sm leading-relaxed text-muted-foreground">
          <p>
            Apple, iPad, iPhone, Lightning, Mac, MacBook Air, MacBook Neo and macOS are trademarks
            of Apple Inc., registered in the U.S. and other countries and regions.
          </p>
          <p>
            Windows is a trademark of the Microsoft group of companies. Linux is the registered
            trademark of Linus Torvalds in the U.S. and other countries. GitHub is a trademark of
            GitHub, Inc. Debian is a registered trademark of Software in the Public Interest, Inc.
            Ubuntu is a registered trademark of Canonical Ltd.
          </p>
          <p>
            Raspberry Pi is a trademark of Raspberry Pi Ltd. Microchip is a registered trademark of
            Microchip Technology Incorporated in the U.S.A. and other countries.
          </p>
          <p>USB-C is a registered trademark of USB Implementers Forum.</p>
        </div>
      </FramedSection>
    </>
  );
}
