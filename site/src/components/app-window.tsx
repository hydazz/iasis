import { Ellipsis, History, PanelRight } from "lucide-react";
import type { ReactNode } from "react";

import { Card, CardHeader, CardTitle } from "@/components/ui/card";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";

import styles from "./host-software.module.css";

export function AppWindow({
  subtitle,
  power,
  onPowerChange,
  children,
}: {
  subtitle?: string;
  power: boolean;
  onPowerChange: (power: boolean) => void;
  children: ReactNode;
}) {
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
          {subtitle && <span>{subtitle}</span>}
        </div>
        <ToggleGroup
          size="sm"
          className={styles.mode}
          aria-label="View"
          value={[power ? "power" : "devices"]}
          onValueChange={([view]) => {
            if (view) onPowerChange(view === "power");
          }}
        >
          <ToggleGroupItem value="devices">Devices</ToggleGroupItem>
          <ToggleGroupItem value="power">Power</ToggleGroupItem>
        </ToggleGroup>
        <span className={styles.tools} aria-hidden="true">
          <Ellipsis />
          <History />
          <PanelRight />
        </span>
      </CardHeader>
      {children}
    </Card>
  );
}
