import { Link } from "@tanstack/react-router";
import {
  Activity,
  ArrowLeftRight,
  ArrowRight,
  PlugZap,
  Power,
  UsbCPort,
  type LucideIcon,
} from "lucide-react";
import { useState, type ReactNode } from "react";

import { GuideLink } from "@/components/guide-link";
import { FramedSection, Lead, SplitSection } from "@/components/page-section";
import { Stage } from "@/components/stage";
import { Badge } from "@/components/ui/badge";
import { Button, textLink } from "@/components/ui/button";
import { Confetti } from "@/components/ui/confetti";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { ShimmerButton } from "@/components/ui/shimmer-button";
import { Slider } from "@/components/ui/slider";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import { guides } from "@/content";
import { cn } from "@/lib/utils";

const specs: { icon: LucideIcon; value: string; label: string }[] = [
  { icon: UsbCPort, value: "5 x USB-C", label: "Individually switched" },
  { icon: ArrowLeftRight, value: "10 Gbps", label: "Shared host link" },
  { icon: PlugZap, value: "USB PD", label: "Up to 80 W per port" },
  { icon: Activity, value: "Power Timeline", label: "Voltage and PD events" },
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

export function HostPlatforms() {
  return (
    <ul aria-label="Supported hosts" className="flex gap-2">
      {["macOS", "Windows", "Linux"].map((host) => (
        <li key={host}>
          <Badge variant="outline">{host}</Badge>
        </li>
      ))}
    </ul>
  );
}

// Volts that the 5 V fan won't survive.
const tooMuch = 12;
const fan = { x: 0.47, y: 0.54 };
const sparks = {
  origin: fan,
  particleCount: 70,
  spread: 360,
  startVelocity: 20,
  ticks: 45,
  scalar: 0.45,
  shapes: ["circle" as const],
  colors: ["#fff3b0", "#ffd23f", "#ff8c1a", "#ff4d00"],
};
const smoke = {
  origin: fan,
  particleCount: 22,
  spread: 70,
  startVelocity: 7,
  gravity: -0.3,
  ticks: 130,
  scalar: 2.8,
  flat: true,
  shapes: ["circle" as const],
  colors: ["#6e6e6e", "#8f8f8f", "#b5b5b5"],
};

export function PortsSection() {
  const [on, setOn] = useState(true);
  const [volts, setVolts] = useState(5);
  const [broken, setBroken] = useState(false);
  const set = (power: boolean, voltage: number) => {
    setOn(power);
    setVolts(voltage);
    setBroken(power && voltage >= tooMuch);
  };
  return (
    <SplitSection
      aria-labelledby="ports-title"
      bleed
      aside={
        <div className="relative w-full">
          <Stage
            scene="fan"
            state={broken ? "broken" : on ? String(volts) : "off"}
            className="aspect-[4/3] w-full md:aspect-auto md:h-full md:min-h-[30rem]"
          />
          {broken &&
            [smoke, sparks].map((options) => (
              <Confetti
                key={options.spread}
                aria-hidden="true"
                className={cn(
                  "pointer-events-none absolute inset-0 size-full",
                  options === smoke && "opacity-70 blur-[5px]",
                )}
                globalOptions={{ resize: true, useWorker: false, disableForReducedMotion: true }}
                options={options}
              />
            ))}
          <p role="status" className="absolute inset-x-0 top-[4%] text-center md:top-[12%]">
            {broken && (
              <span className="inline-block -rotate-6 text-4xl font-semibold tracking-tight transition duration-300 starting:scale-50 starting:opacity-0">
                Oops!
              </span>
            )}
          </p>
        </div>
      }
    >
      <h2 id="ports-title">Control Each Port</h2>
      <Lead>
        Each port switches on its own and can supply 4.2-20 V. There's a 5 V fan on port 3.
      </Lead>
      <div className="flex max-w-sm flex-col gap-3">
        <div className="flex justify-between text-sm">
          <span id="voltage-label">Voltage</span>
          <span className="text-muted-foreground tabular-nums">{volts} V</span>
        </div>
        <Slider
          aria-labelledby="voltage-label"
          min={4.2}
          max={20}
          step={0.1}
          value={[volts]}
          disabled={broken}
          onValueChange={(value) => set(on, Array.isArray(value) ? value[0] : value)}
        />
      </div>
      <div className="flex flex-wrap items-center gap-x-6 gap-y-4">
        <Button size="lg" onClick={() => (broken ? set(true, 5) : set(!on, volts))}>
          <Power data-icon="inline-start" />
          {broken ? "Replace Fan" : on ? "Turn Fan Off" : "Turn Fan On"}
        </Button>
        <Link to="/hardware" className={textLink}>
          Explore Hardware <ArrowRight data-icon="inline-end" />
        </Link>
      </div>
    </SplitSection>
  );
}

const times = [
  { model: "MacBook Air (M5)", link: "USB 3", one: "4 min", five: "7 min" },
  { model: "MacBook Air (M1)", link: "USB 2", one: "14 min", five: "53 min" },
];

export function RestoreTimes() {
  return (
    <Table className="tabular-nums">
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
          Iasis can put Apple devices into DFU and install a fresh copy of the OS. Macs, iPhones and
          iPads can share a batch.
        </Lead>
        <Link to="/apple-deployment" className={textLink}>
          Apple Deployment <ArrowRight data-icon="inline-end" />
        </Link>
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
      <h2 id="activation-title">Activation & Enrollment</h2>
      <Lead>
        Iasis can activate iPhones and iPads and start Automated Device Enrollment without someone
        tapping through Setup Assistant. If it asks for a sign-in, finish on the device.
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
                Macs need support in the Linux USB network driver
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
          A laptop can power Iasis over USB-C. Even a table without a power point can be a restore
          bench.
        </Lead>
        <GuideLink href={`${guides.hub}#power`}>Power</GuideLink>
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
