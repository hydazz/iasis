import { createFileRoute } from "@tanstack/react-router";
import { useState } from "react";

import { ChipSection } from "@/components/chips";
import { GuideLink } from "@/components/guide-link";
import { HubScreen } from "@/components/hub-screen";
import { PageHero } from "@/components/page-hero";
import { FramedSection, Lead, SplitSection } from "@/components/page-section";
import { Stage } from "@/components/stage";
import { Button } from "@/components/ui/button";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import { guides } from "@/content";
import { seo } from "@/lib/seo";

export const Route = createFileRoute("/hardware")({
  head: () =>
    seo({
      title: "Hardware",
      description:
        "Explore the mainboard, follow the USB traces and see how the 5 ports share power.",
      pathname: "/hardware",
    }),
  component: Hardware,
});

const limits = [
  { connection: "Input", power: "Up to 100 W" },
  { connection: "Device voltages", power: "5, 9, 15 or 20 V, depending on the supply" },
  { connection: "Single port", power: "Up to 3 A (60 W at 20 V)" },
  {
    connection: "Across all ports",
    power: "Available supply power after board and cable losses",
  },
];

function PortsSection() {
  const [on, setOn] = useState(true);
  const [status, setStatus] = useState("");
  const run = () => {
    setOn(!on);
    setStatus(on ? "Port 3 is off." : "Port 3 is on.");
  };
  return (
    <FramedSection aria-labelledby="ports-title" className="grid md:grid-cols-2">
      <div className="site-cell flex flex-col gap-5 md:pb-8">
        <h2 id="ports-title">Programmable Ports</h2>
        <Lead>
          Power-cycle a stuck peripheral or check the voltage it negotiated, from the command line
          or the local API. There's a USB fan on port 3. Give it a break.
        </Lead>
        <GuideLink href={guides.cli}>Command Line</GuideLink>
      </div>
      <Stage
        scene="fan"
        state={on ? "on" : "off"}
        label="A USB desk fan on port 3, beside devices on the other ports."
        className="aspect-[4/3] border-y md:col-start-2 md:row-span-2 md:row-start-1 md:aspect-auto md:min-h-[30rem] md:border-y-0 md:border-l"
      />
      <div className="site-cell flex flex-col gap-3 md:pt-0">
        <div className="flex max-w-md flex-wrap items-center gap-3 rounded-xl border bg-card py-2 pr-2 pl-4 shadow-xs">
          <code className="min-w-0 flex-1 font-mono text-sm">
            <span className="text-muted-foreground select-none">$ </span>
            iasis power 3 {on ? "off" : "on"}
          </code>
          <Button onClick={run}>Run Command</Button>
        </div>
        <p role="status" className="min-h-5 pl-4 text-sm text-muted-foreground">
          {status}
        </p>
      </div>
    </FramedSection>
  );
}

function Hardware() {
  return (
    <>
      <PageHero
        title="Inside Iasis"
        visual={
          <Stage
            scene="clear"
            spin
            label="Mainboard inside the clear case. Drag to turn it."
            className="absolute inset-0"
          />
        }
      >
        <Lead>
          Each USB-C port can switch its power independently and send Apple's DFU and reboot
          commands over the cable.
        </Lead>
        <GuideLink href={guides.boardFiles}>Mainboard Files</GuideLink>
      </PageHero>
      <PortsSection />
      <ChipSection chip="rp2354" />
      <ChipSection chip="usb7206c" />
      <SplitSection
        aria-labelledby="power-title"
        aside={
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>Connection</TableHead>
                <TableHead>Power</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {limits.map(({ connection, power }) => (
                <TableRow key={connection}>
                  <TableHead scope="row" className="font-normal">
                    {connection}
                  </TableHead>
                  <TableCell className="whitespace-normal">{power}</TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        }
      >
        <h2 id="power-title">Power Delivery</h2>
        <Lead>
          For charging, plug a USB-C PD supply into the back. Leave it connected during a restore.
          Unplugging it cuts power to the ports using it.
        </Lead>
        <GuideLink href={`${guides.mainboard}#power`}>Power and Charging</GuideLink>
      </SplitSection>
      <SplitSection aria-labelledby="controls-title" aside={<HubScreen />}>
        <h2 id="controls-title">Button and Screen</h2>
        <Lead>
          Tap the button to select a port. Its voltage or restore progress shows on the screen. Hold
          to open Actions.
        </Lead>
        <GuideLink href={`${guides.mainboard}#controls`}>Controls</GuideLink>
      </SplitSection>
    </>
  );
}
