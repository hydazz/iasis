import { createFileRoute } from "@tanstack/react-router";

import enclosure from "@/assets/parts/case.webp";
import { ChipSection } from "@/components/chips";
import { GuideLink } from "@/components/guide-link";
import { HubScreen } from "@/components/hub-screen";
import { PageHero } from "@/components/page-hero";
import { Lead, SplitSection } from "@/components/page-section";
import { Stage } from "@/components/stage";
import { Table, TableBody, TableCell, TableHead, TableRow } from "@/components/ui/table";
import { guides } from "@/content";
import { seo } from "@/lib/seo";

export const Route = createFileRoute("/hardware")({
  head: () =>
    seo({
      title: "Hardware",
      description:
        "Inside the Iasis USB-C hub. Each of its 5 ports has independent power control and voltage sensing.",
      pathname: "/hardware",
    }),
  component: Hardware,
});

function Specifications({ rows }: { rows: [string, string][] }) {
  return (
    <Table>
      <TableBody>
        {rows.map(([name, value]) => (
          <TableRow key={name}>
            <TableHead scope="row" className="whitespace-normal">
              {name}
            </TableHead>
            <TableCell className="whitespace-normal">{value}</TableCell>
          </TableRow>
        ))}
      </TableBody>
    </Table>
  );
}

function Hardware() {
  return (
    <>
      <PageHero
        title="Inside Iasis"
        visual={<Stage scene="clear" label="Iasis board" className="absolute inset-0" />}
      >
        <Lead>
          All 5 ports share a 10 Gbps link to your computer. Each has its own USB PD controller and
          buck-boost converter.
        </Lead>
        <GuideLink href={guides.boardFiles}>Board Files</GuideLink>
      </PageHero>
      <SplitSection
        aria-labelledby="power-title"
        aside={
          <Specifications
            rows={[
              ["USB PD input", "Up to 100 W"],
              ["USB PD output", "5, 9, 15 and 20 V"],
              ["Port current", "3 A, 4 A at 20 V"],
              ["Port power", "Up to 80 W"],
              ["Adjustable output", "4.2-20 V in 20 mV steps"],
            ]}
          />
        }
      >
        <h2 id="power-title">Power Delivery</h2>
        <Lead>
          Your computer can power Iasis and a few small peripherals. Connect an external supply for
          USB Power Delivery on all 5 ports.
        </Lead>
        <GuideLink href={`${guides.hub}#power`}>Choosing a Supply</GuideLink>
      </SplitSection>
      <ChipSection chip="rp2354" />
      <ChipSection chip="usb7206c" />
      <SplitSection aria-labelledby="controls-title" aside={<HubScreen />}>
        <h2 id="controls-title">Screen &amp; Button</h2>
        <Lead>
          Tap the button to step through the ports and check each device's power agreement or
          restore progress. Hold it to open Actions.
        </Lead>
        <Lead>
          DFU and restart run on the hub itself. All you need is a{" "}
          <span className="whitespace-nowrap">USB-C</span> supply.
        </Lead>
        <GuideLink href={`${guides.hub}#controls`}>Hub Controls</GuideLink>
      </SplitSection>
      <SplitSection
        aria-labelledby="case-title"
        aside={
          <img
            src={enclosure}
            width={1200}
            height={750}
            loading="lazy"
            alt="Iasis case with a window for the screen"
            className="h-auto w-full"
          />
        }
      >
        <h2 id="case-title">Case &amp; Display</h2>
        <Specifications
          rows={[
            ["Dimensions", "136.8 x 105.6 x 17.6 mm"],
            ["Display", "1.3-inch OLED"],
            ["Resolution", "128 x 64 pixels"],
          ]}
        />
      </SplitSection>
    </>
  );
}
