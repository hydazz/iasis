import {
  CircleCheck,
  Cable,
  Ellipsis,
  History,
  Laptop,
  PanelRight,
  Plug,
  RotateCcw,
  Zap,
} from "lucide-react";

import { Card, CardHeader, CardTitle } from "@/components/ui/card";
import { Progress } from "@/components/ui/progress";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";

import { PhoneIcon, TabletIcon } from "./device-icons";

import styles from "./host-software.module.css";

type Step = "dfu" | number | "done";

// One moment in a batch restore, drawn from what the macOS, Windows and Linux apps share.
// `minutes` is the whole restore, for the time left.
const devices: {
  name: string;
  model: string;
  icon: typeof Laptop;
  usb?: "USB 2" | "USB 3";
  power: string;
  minutes: number;
  step: Step;
  installed?: string;
}[] = [
  {
    name: "iPhone 16e",
    model: "iPhone17,5",
    icon: PhoneIcon,
    usb: "USB 2",
    power: "9 V 1.2 A (10.8 W)",
    minutes: 8,
    step: 74,
  },
  {
    name: "iPad (A16)",
    model: "iPad15,7",
    icon: TabletIcon,
    usb: "USB 2",
    power: "9 V 1.5 A (13.5 W)",
    minutes: 12,
    step: 55,
  },
  {
    name: "MacBook Air (13-inch, M5)",
    model: "Mac17,3",
    icon: Laptop,
    usb: "USB 3",
    power: "20 V 0.9 A (18 W)",
    minutes: 5,
    step: "done",
    installed: "macOS 27.2",
  },
  {
    name: "iPhone 15",
    model: "iPhone15,4",
    icon: PhoneIcon,
    power: "9 V 0.6 A (5.4 W)",
    minutes: 9,
    step: "dfu",
  },
  {
    name: "MacBook Neo",
    model: "Mac17,5",
    icon: Laptop,
    usb: "USB 3",
    power: "15 V 0.8 A (12 W)",
    minutes: 5,
    step: 82,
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

const active = devices.filter(({ step }) => step !== "done");
const subtitle = `${active.length} restores — ${about(
  Math.max(...active.map(({ minutes, step }) => minutesLeft(minutes, step))),
)} remaining`;

function Mark({ step, label }: { step: Step; label: string }) {
  if (step === "done") return <CircleCheck className={styles.done} aria-label={label} />;
  return (
    <span
      className={styles.ring}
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

export function HostMock() {
  return (
    <Card className={styles.window} role="group" aria-label="Iasis app preview">
      <CardHeader className={styles.bar}>
        <span className={styles.lamps} aria-hidden="true">
          <i />
          <i />
          <i />
        </span>
        <div className={styles.titles}>
          <CardTitle className={styles.appTitle}>Iasis</CardTitle>
          <span>{subtitle}</span>
        </div>
        <span className={styles.tools} aria-hidden="true">
          <Ellipsis />
          <History />
          <PanelRight />
        </span>
      </CardHeader>
      <Tabs orientation="vertical" defaultValue={devices[1].name} className={styles.split}>
        <div className={styles.listPane}>
          <div className={styles.hub}>
            <strong>Obliterator</strong>
            <Cable className={styles.usb3} aria-label="Connected at 10 Gbit/s" />
            <span>
              <Plug aria-hidden="true" />
              62 / 70 W
            </span>
          </div>
          <TabsList activateOnFocus aria-label="Connected devices" className={styles.deviceList}>
            {devices.map(({ name, icon: Device, usb, step }, i) => (
              <TabsTrigger
                value={name}
                key={name}
                className={styles.device}
                aria-label={`Port ${i + 1}, ${name}, ${activity(step)}`}
              >
                <span className={styles.port}>{i + 1}</span>
                <Device className={styles.deviceIcon} aria-hidden="true" />
                <span className={styles.deviceName}>{name}</span>
                <span className={styles.marks} aria-hidden="true">
                  {usb ? <Cable data-usb3={usb === "USB 3" || undefined} /> : <i />}
                  <Zap />
                  <Mark step={step} label={activity(step)} />
                </span>
              </TabsTrigger>
            ))}
          </TabsList>
        </div>
        {devices.map(({ name, model, icon: Device, usb, power, minutes, step, installed }, i) => (
          <TabsContent
            key={name}
            value={name}
            keepMounted
            // Inactive panels keep their box instead of taking the hidden attribute.
            render={(props) => <div {...props} hidden={undefined} />}
            className={styles.inspector}
          >
            <div className={styles.identity}>
              <Device aria-hidden="true" />
              <div>
                <strong>{name}</strong>
                <span>{model}</span>
              </div>
            </div>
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
                    <Progress value={step} aria-label={`${name} restore progress`} />
                    <span>
                      {phase(step)}{" "}
                      <span className={styles.estimate}>— {about(minutesLeft(minutes, step))}</span>
                    </span>
                  </>
                )}
              </div>
            </div>
            <dl className={styles.details}>
              <div>
                <dt>Port</dt>
                <dd>Obliterator · {i + 1}</dd>
              </div>
              {usb && (
                <div>
                  <dt>USB</dt>
                  <dd>{usb}</dd>
                </div>
              )}
              <div>
                <dt>Power</dt>
                <dd>{power}</dd>
              </div>
            </dl>
          </TabsContent>
        ))}
      </Tabs>
    </Card>
  );
}
