import { CircleCheck, Laptop, PanelRight, RotateCcw, Usb } from "lucide-react";

import { Card, CardHeader, CardTitle } from "@/components/ui/card";
import { Progress } from "@/components/ui/progress";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";

import { PhoneIcon, TabletIcon } from "./device-icons";

import styles from "./host-software.module.css";

type Step = "dfu" | number | "done";

// One moment in a batch restore. `minutes` is the whole restore, for the time left.
const devices: {
  name: string;
  icon: typeof Laptop;
  usb: string;
  power: string;
  minutes: number;
  step: Step;
}[] = [
  {
    name: "iPhone 16e",
    icon: PhoneIcon,
    usb: "USB 2",
    power: "9 V 1.5 A (13.5 W)",
    minutes: 8,
    step: 74,
  },
  {
    name: "iPad (A16)",
    icon: TabletIcon,
    usb: "USB 2",
    power: "9 V 2 A (18 W)",
    minutes: 12,
    step: 55,
  },
  {
    name: "MacBook Air (M4)",
    icon: Laptop,
    usb: "USB 3",
    power: "20 V 1.5 A (30 W)",
    minutes: 5,
    step: "done",
  },
  {
    name: "iPhone 15",
    icon: PhoneIcon,
    usb: "USB 2",
    power: "9 V 1 A (9 W)",
    minutes: 9,
    step: "dfu",
  },
  {
    name: "MacBook Neo",
    icon: Laptop,
    usb: "USB 3",
    power: "20 V 1 A (20 W)",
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

function remaining(minutes: number, percent: number) {
  const left = Math.round(minutes * (1 - percent / 100));
  return left === 0 ? "Less than a minute" : `About ${left} min`;
}

function activity(step: Step) {
  if (step === "dfu") return "Preparing to Restore";
  if (step === "done") return undefined;
  return `Restoring ${step}%`;
}

export function HostMock() {
  return (
    <Card className={styles.window} role="group" aria-label="Iasis device list and inspector">
      <CardHeader className={styles.bar}>
        <span className={styles.lamps} aria-hidden="true">
          <i />
          <i />
          <i />
        </span>
        <CardTitle className={styles.appTitle}>Iasis</CardTitle>
        <PanelRight aria-hidden="true" />
      </CardHeader>
      <Tabs orientation="vertical" defaultValue={devices[1].name} className={styles.split}>
        <div className={styles.listPane}>
          <div className={styles.hub}>
            <strong>Obliterator</strong>
            <span>
              <Usb aria-hidden="true" />
              10 Gbit/s
            </span>
          </div>
          <TabsList activateOnFocus aria-label="Connected devices" className={styles.deviceList}>
            {devices.map(({ name, icon: Device, step }, i) => {
              const doing = activity(step);
              return (
                <TabsTrigger
                  value={name}
                  key={name}
                  className={styles.device}
                  aria-label={[`Port ${i + 1}`, name, step === "dfu" && "Entering DFU", doing]
                    .filter(Boolean)
                    .join(", ")}
                >
                  <span
                    className={styles.port}
                    data-light={step === "dfu" ? "white" : step === "done" ? "green" : "purple"}
                  >
                    {i + 1}
                  </span>
                  <Device className={styles.deviceIcon} aria-hidden="true" />
                  <span className={styles.deviceName}>
                    {name}
                    {step === "dfu" && <span className={styles.note}> Entering DFU</span>}
                  </span>
                  {step === "done" ? (
                    <span className={styles.ringPlace} />
                  ) : (
                    <span
                      className={styles.ring}
                      title={doing}
                      data-spinning={step === "dfu" || undefined}
                      style={
                        typeof step === "number"
                          ? {
                              backgroundImage: `conic-gradient(currentColor ${step}%, var(--track) 0)`,
                            }
                          : undefined
                      }
                    />
                  )}
                </TabsTrigger>
              );
            })}
          </TabsList>
        </div>
        {devices.map(({ name, icon: Device, usb, power, minutes, step }, i) => {
          return (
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
                  {step === "dfu" && <span>Entering DFU</span>}
                </div>
              </div>
              <div className={styles.operation}>
                {step === "done" ? (
                  <CircleCheck className={styles.done} aria-hidden="true" />
                ) : (
                  <RotateCcw aria-hidden="true" />
                )}
                <div>
                  <strong>Restore</strong>
                  {typeof step === "number" && (
                    <>
                      <Progress value={step} aria-label={`${name} restore progress`} />
                      <span>
                        {phase(step)} — {remaining(minutes, step)}
                      </span>
                    </>
                  )}
                  {step === "done" && <span>Erase Confirmed</span>}
                </div>
              </div>
              <dl className={styles.details}>
                <div>
                  <dt>Port</dt>
                  <dd>Obliterator · {i + 1}</dd>
                </div>
                <div>
                  <dt>USB</dt>
                  <dd>{usb}</dd>
                </div>
                <div>
                  <dt>Power</dt>
                  <dd>{power}</dd>
                </div>
              </dl>
            </TabsContent>
          );
        })}
      </Tabs>
    </Card>
  );
}
