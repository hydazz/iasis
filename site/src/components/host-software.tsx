import {
  Cable,
  CircleCheck,
  CircuitBoard,
  Laptop,
  Plug,
  RotateCcw,
  Webcam,
  Zap,
} from "lucide-react";
import { useState } from "react";

import { AppWindow } from "@/components/app-window";
import { Progress } from "@/components/ui/progress";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";

import { PhoneIcon, TabletIcon } from "./device-icons";

import styles from "./host-software.module.css";

type Step = "dfu" | number | "done";

type Restore = { step: Step; minutes: number; installed?: string };

type Port = {
  device: string;
  label?: string;
  icon: typeof Laptop;
  mbps?: number;
  connected?: string[];
  // PD contracts and USB-C advertisements, in volts and milliamps.
  pd?: boolean;
  volts: number;
  milliamps: number;
  measured: string;
  reserved: string;
  policy?: string;
  model?: string;
  restore?: Restore;
};

const bench: Port[] = [
  {
    device: "USB Hub",
    label: "Console",
    icon: Cable,
    mbps: 5000,
    connected: ["USB Keyboard", "USB Mouse"],
    volts: 5,
    milliamps: 1500,
    measured: "5.08 V",
    reserved: "8 W",
    policy: "Limit 10 W",
  },
  {
    device: "Webcam",
    icon: Webcam,
    mbps: 480,
    volts: 5,
    milliamps: 900,
    measured: "5.08 V",
    reserved: "4.7 W",
  },
  {
    device: "Dev Board",
    icon: CircuitBoard,
    mbps: 12,
    volts: 5,
    milliamps: 900,
    measured: "5.08 V",
    reserved: "4.7 W",
  },
  {
    device: "MacBook Air",
    icon: Laptop,
    mbps: 480,
    pd: true,
    volts: 20,
    milliamps: 1500,
    measured: "20.05 V",
    reserved: "30.4 W",
    policy: "Priority 30 W",
  },
  {
    device: "USB-C Device",
    icon: Plug,
    pd: true,
    volts: 15,
    milliamps: 1000,
    measured: "15.04 V",
    reserved: "15.2 W",
  },
];

const batch: (Port & { restore: Restore })[] = [
  {
    device: "iPhone 16e",
    model: "iPhone17,5",
    icon: PhoneIcon,
    mbps: 480,
    pd: true,
    volts: 9,
    milliamps: 1200,
    measured: "9.06 V",
    reserved: "11.1 W",
    restore: { minutes: 8, step: 74 },
  },
  {
    device: "iPad (A16)",
    model: "iPad15,7",
    icon: TabletIcon,
    mbps: 480,
    pd: true,
    volts: 9,
    milliamps: 1500,
    measured: "9.06 V",
    reserved: "13.9 W",
    restore: { minutes: 12, step: 55 },
  },
  {
    device: "MacBook Air (13-inch, M5)",
    model: "Mac17,3",
    icon: Laptop,
    mbps: 10000,
    pd: true,
    volts: 20,
    milliamps: 900,
    measured: "20.05 V",
    reserved: "18.2 W",
    restore: { minutes: 5, step: "done", installed: "macOS 27.2" },
  },
  {
    device: "iPhone 15",
    model: "iPhone15,4",
    icon: PhoneIcon,
    pd: true,
    volts: 9,
    milliamps: 600,
    measured: "9.06 V",
    reserved: "5.5 W",
    restore: { minutes: 9, step: "dfu" },
  },
  {
    device: "MacBook Neo",
    model: "Mac17,5",
    icon: Laptop,
    mbps: 5000,
    pd: true,
    volts: 15,
    milliamps: 800,
    measured: "15.04 V",
    reserved: "12.2 W",
    restore: { minutes: 5, step: 82 },
  },
];

// RestoreKit's names for the restore phases.
function phase(percent: number) {
  if (percent < 45) return "Uploading filesystem";
  if (percent < 80) return "Verifying filesystem";
  return "Flashing firmware";
}

function minutesLeft(minutes: number, step: Step) {
  if (step === "done") return 0;
  return Math.round(minutes * (1 - (step === "dfu" ? 0 : step) / 100));
}

function about(minutes: number) {
  return minutes === 0 ? "Less than a minute" : `About ${minutes} min`;
}

function activity(step: Step) {
  if (step === "dfu") return "Entering DFU";
  if (step === "done") return "Restore Complete";
  return `Restoring ${step}%`;
}

const active = batch.map((port) => port.restore).filter(({ step }) => step !== "done");
const subtitle = `${active.length} restores — ${about(
  Math.max(...active.map(({ minutes, step }) => minutesLeft(minutes, step))),
)} remaining`;

function Mark({ step }: { step: Step }) {
  const label = activity(step);
  if (step === "done") return <CircleCheck className={styles.done} aria-label={label} />;
  return (
    <span
      className={styles.ring}
      role="img"
      aria-label={label}
      title={label}
      data-spinning={step === "dfu" || undefined}
      style={
        typeof step === "number"
          ? { backgroundImage: `conic-gradient(currentColor ${step}%, var(--track) 0)` }
          : undefined
      }
    />
  );
}

function Operation({ step, minutes, installed }: Restore) {
  return (
    <div className={styles.operation}>
      {step === "done" ? (
        <CircleCheck className={styles.done} aria-hidden="true" />
      ) : step === "dfu" ? (
        <span className={styles.ring} data-spinning aria-hidden="true" />
      ) : (
        <RotateCcw aria-hidden="true" />
      )}
      <div>
        {step === "dfu" ? (
          <strong>{activity(step)}</strong>
        ) : (
          <strong className={styles.labeled}>
            Restore
            {installed && <span>{installed}</span>}
          </strong>
        )}
        {typeof step === "number" && (
          <>
            <Progress value={step} aria-label="Restore progress" />
            <span className={styles.estimate}>
              {phase(step)} — {about(minutesLeft(minutes, step))}
            </span>
          </>
        )}
      </div>
    </div>
  );
}

function link(mbps: number) {
  return mbps >= 1000 ? "USB 3 (" + mbps / 1000 + " Gb/s)" : "USB 2 (" + mbps + " Mb/s)";
}

// Matches the app: "5 V 900 mA", "20 V 1.5 A".
function contract({ volts, milliamps }: Port) {
  const current = milliamps < 1000 ? milliamps + "\u00a0mA" : milliamps / 1000 + "\u00a0A";
  return volts + "\u00a0V " + current;
}

function watts({ volts, milliamps }: Port) {
  return (volts * milliamps) / 1000 + "\u00a0W";
}

function Rows({ rows }: { rows: [string, string | undefined][] }) {
  return (
    <dl className={styles.details}>
      {rows.map(
        ([name, value]) =>
          value && (
            <div key={name}>
              <dt>{name}</dt>
              <dd>{value}</dd>
            </div>
          ),
      )}
    </dl>
  );
}

function Inspector({
  port,
  hub,
  number,
  power,
}: {
  port: Port;
  hub: string;
  number: number;
  power: boolean;
}) {
  const { device, label, icon: Device, model, mbps, connected, restore } = port;
  const agreement: [string, string] = [
    port.pd ? "PD Contract" : "Advertised Power",
    contract(port) + " (" + watts(port) + ")",
  ];
  return (
    <TabsContent
      value={number}
      // The tallest inspector sets the height for all 5 selections.
      keepMounted
      render={(props) => <div {...props} hidden={undefined} />}
      className={styles.inspector}
    >
      <div className={styles.identity}>
        <Device aria-hidden="true" />
        <div>
          <strong>{device}</strong>
          {model && <span>{model}</span>}
        </div>
      </div>
      {restore && <Operation {...restore} />}
      {/* Both views keep their place, so switching between them moves nothing. */}
      <div className={styles.views}>
        <div data-hidden={power || undefined} inert={power}>
          <Rows
            rows={[
              ["Port", hub + " · " + number],
              ["Label", label],
              ["USB Link", mbps ? link(mbps) : undefined],
              agreement,
            ]}
          />
          {connected && (
            <>
              <strong className={styles.connected}>Connected Devices</strong>
              <ul className={styles.details}>
                {connected.map((child) => (
                  <li key={child}>{child}</li>
                ))}
              </ul>
            </>
          )}
        </div>
        <div data-hidden={!power || undefined} inert={!power}>
          <Rows
            rows={[
              ["Power Policy", port.policy ?? "Automatic"],
              ["Voltage", port.measured.replace(" ", "\u00a0")],
              agreement,
              ["Reserved", port.reserved.replace(" ", "\u00a0")],
            ]}
          />
        </div>
      </div>
    </TabsContent>
  );
}

export function AppPreview({
  initialView,
  deployment = false,
}: {
  initialView: "devices" | "power";
  deployment?: boolean;
}) {
  const [power, setPower] = useState(initialView === "power");
  const devices = deployment ? batch : bench;
  const hub = deployment ? "Obliterator" : "Workbench";
  return (
    <AppWindow subtitle={deployment ? subtitle : undefined} power={power} onPowerChange={setPower}>
      <Tabs
        orientation="vertical"
        defaultValue={deployment ? 2 : initialView === "power" ? 4 : 1}
        className={styles.split}
      >
        <div className={styles.listPane}>
          <div className={styles.hub}>
            <strong>{hub}</strong>
            <Cable className={styles.usb3} aria-label="Connected at 10 Gb/s" />
            <span title="Reserved power and budget">
              <Plug aria-hidden="true" />
              {deployment ? 61 : 63} / 86 W
            </span>
          </div>
          <TabsList activateOnFocus aria-label="Ports" className={styles.deviceList}>
            {devices.map((port, i) => {
              const { device, label, icon: Device, mbps, restore, policy } = port;
              return (
                <TabsTrigger value={i + 1} key={i + 1} className={styles.device}>
                  <span className={styles.port}>
                    <span className="sr-only">Port </span>
                    {i + 1}
                  </span>
                  <Device className={styles.deviceIcon} aria-hidden="true" />
                  <span className={styles.deviceName}>{device}</span>
                  {label && <span className={styles.label}>{label}</span>}
                  <span className={styles.marks}>
                    {power ? (
                      <span className={styles.reading}>
                        {policy && <span>{policy}</span>}
                        {contract(port)}
                      </span>
                    ) : mbps ? (
                      <Cable data-usb3={mbps >= 5000 || undefined} aria-label={link(mbps)} />
                    ) : (
                      <i />
                    )}
                    <Zap aria-label="Power on" />
                  </span>
                  {restore && <Mark step={restore.step} />}
                </TabsTrigger>
              );
            })}
          </TabsList>
        </div>
        {devices.map((port, i) => (
          <Inspector key={i + 1} port={port} hub={hub} number={i + 1} power={power} />
        ))}
      </Tabs>
    </AppWindow>
  );
}
