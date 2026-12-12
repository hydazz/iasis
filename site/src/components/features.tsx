import { Link } from "@tanstack/react-router";
import {
  ArrowLeftRight,
  ArrowRight,
  PlugZap,
  SlidersHorizontal,
  UsbCPort,
  type LucideIcon,
} from "lucide-react";
import type { ReactNode } from "react";

import { GuideLink } from "@/components/guide-link";
import { FramedSection, Lead, SplitSection } from "@/components/page-section";
import { Stage } from "@/components/stage";
import { Badge } from "@/components/ui/badge";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { ShimmerButton } from "@/components/ui/shimmer-button";
import {
  Table,
  TableBody,
  TableCaption,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import { guides } from "@/content";

const specs: { icon: LucideIcon; value: string; label: string }[] = [
  { icon: UsbCPort, value: "5 × USB-C", label: "Device ports" },
  { icon: ArrowLeftRight, value: "10 Gbps", label: "Shared host link" },
  { icon: PlugZap, value: "USB PD", label: "Up to 60 W per port" },
  { icon: SlidersHorizontal, value: "Per-Port Control", label: "Power, DFU and reboot" },
];

export function Specs() {
  return (
    <section aria-label="Specifications" className="site-container frame my-(--site-gap)">
      <ul className="grid grid-cols-2 gap-px bg-border lg:grid-cols-4">
        {specs.map(({ icon: Icon, value, label }) => (
          <li
            key={label}
            className="@container flex flex-col gap-2 bg-background px-3 py-6 sm:ps-(--site-pad) md:py-8"
          >
            <Icon className="mb-2 size-6 text-muted-foreground" strokeWidth={1.5} />
            <span className="text-[clamp(1rem,13.5cqi,1.875rem)] leading-snug font-medium tracking-[-0.03em]">
              {value}
            </span>
            <span className="text-sm text-pretty text-muted-foreground">{label}</span>
          </li>
        ))}
      </ul>
    </section>
  );
}

const times = [
  { model: "MacBook Air (M5)", link: "USB 3", one: "4 min", five: "7.5 min" },
  { model: "MacBook Air (M1)", link: "USB 2", one: "13 min", five: "48 min" },
];

function RestoreTimes() {
  return (
    <Table className="tabular-nums">
      <TableCaption className="mt-3 text-left text-xs">
        With the restore image already downloaded.
      </TableCaption>
      <TableHeader>
        <TableRow>
          <TableHead>Mac</TableHead>
          <TableHead className="text-right" aria-label="1 at a time">
            1×
          </TableHead>
          <TableHead className="text-right" aria-label="5 together">
            5×
          </TableHead>
        </TableRow>
      </TableHeader>
      <TableBody>
        {times.map(({ model, link, one, five }) => (
          <TableRow key={model}>
            <TableHead scope="row" className="py-2 font-normal whitespace-normal">
              <span className="flex flex-wrap items-center gap-x-2 gap-y-1">
                {model} <Badge variant="outline">{link}</Badge>
              </span>
            </TableHead>
            <TableCell className="text-right">{one}</TableCell>
            <TableCell className="text-right">{five}</TableCell>
          </TableRow>
        ))}
      </TableBody>
    </Table>
  );
}

export function RestoreSection() {
  return (
    <FramedSection aria-labelledby="restore-title" className="grid md:grid-cols-2">
      <div className="site-cell flex flex-col gap-5 max-md:pb-0">
        <h2 id="restore-title">Restore 5 at Once</h2>
        <Lead>
          Pick the devices to erase. Iasis gets them into DFU or recovery and installs a fresh copy
          of the OS. Need to keep the data? Choose Revive.
        </Lead>
      </div>
      <div className="site-cell flex min-w-0 items-center max-md:pt-5 md:border-l">
        <RestoreTimes />
      </div>
      <Stage scene="restore" className="aspect-square border-t md:col-span-2 md:aspect-[12/5]" />
    </FramedSection>
  );
}

export function ActivationSection() {
  return (
    <SplitSection
      aria-labelledby="activation-title"
      bleed
      aside={
        <Stage scene="activation" className="aspect-[4/3] w-full md:aspect-auto md:min-h-[32rem]" />
      }
    >
      <h2 id="activation-title">Activation and Enrollment</h2>
      <Lead>
        Iasis can activate a batch of iPhones and iPads and start enrollment without someone tapping
        through Setup Assistant on each one. If Setup Assistant asks for a sign-in, finish
        enrollment on the device.
      </Lead>
      <GuideLink href={guides.setup}>Setup Options</GuideLink>
    </SplitSection>
  );
}

function Feature({
  id,
  title,
  stage,
  children,
}: {
  id: string;
  title: string;
  stage: ReactNode;
  children: ReactNode;
}) {
  return (
    <section
      aria-labelledby={`${id}-title`}
      className="flex flex-col bg-background md:row-span-2 md:grid md:grid-rows-subgrid"
    >
      <div className="site-cell flex flex-col gap-5">
        <h2 id={`${id}-title`}>{title}</h2>
        {children}
      </div>
      {stage}
    </section>
  );
}

export function CableSections() {
  return (
    <FramedSection className="grid gap-px bg-border md:grid-cols-2 md:grid-rows-[auto_auto]">
      <Feature
        id="sharing"
        title="USB Internet Sharing"
        stage={<Stage scene="sharing" className="aspect-[4/3] border-t" />}
      >
        <Lead>
          Devices can get online for setup over the same cable that restores and charges them.
        </Lead>
        <GuideLink href={guides.sharing}>Set Up USB Sharing</GuideLink>
        <ul aria-label="Hosts" className="flex gap-2">
          <li>
            <Badge variant="outline">macOS</Badge>
          </li>
          <li>
            <Popover>
              <Badge variant="outline" render={<PopoverTrigger openOnHover />}>
                Linux
              </Badge>
              <PopoverContent className="w-auto max-w-64 text-xs">
                Shares with Macs recognised by the Linux USB network driver
              </PopoverContent>
            </Popover>
          </li>
        </ul>
      </Feature>
      <Feature
        id="bench"
        title="A Portable Bench"
        stage={<Stage scene="power" className="aspect-[4/3] border-t" />}
      >
        <Lead>
          A laptop can power Iasis and share its internet connection over USB-C. Even a table
          without a power point can be a restore bench.
        </Lead>
        <GuideLink href={`${guides.mainboard}#power`}>Power and Charging</GuideLink>
      </Feature>
    </FramedSection>
  );
}

export function WaitlistSection() {
  return (
    <FramedSection aria-labelledby="want-title" className="grid md:grid-cols-[1fr_auto]">
      <div className="site-cell flex flex-col gap-5">
        <h2 id="want-title">Want One?</h2>
        <Lead>Get an email when Iasis is available.</Lead>
      </div>
      <div className="site-cell flex items-end border-t md:border-t-0 md:border-l">
        <ShimmerButton render={<Link to="/waitlist" />}>
          Join Waitlist <ArrowRight data-icon="inline-end" />
        </ShimmerButton>
      </div>
    </FramedSection>
  );
}
