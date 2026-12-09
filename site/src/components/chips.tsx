import { useState } from "react";

import { Lead, SplitSection } from "@/components/page-section";
import { Stage } from "@/components/stage";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { cn } from "@/lib/utils";

// These keys match the net groups exported by scripts/chips.py.
const chips = {
  rp2354: {
    title: "RP2354",
    lead: "IasisOS runs on the RP2354. With Iasis on a charging supply, the button can put a device into DFU even with the host unplugged.",
    groups: [
      {
        key: "usb-c",
        name: "USB-C",
        text: "I²C connects the RP2354 to the PD controller on each port.",
        label: "USB-C controller connections on the RP2354.",
      },
      {
        key: "power",
        name: "Power",
        text: "Each port can run from the host or the charging supply. A fault cuts power to that port.",
        label: "Port power switch connections on the RP2354.",
      },
      {
        key: "sensing",
        name: "Sensing",
        text: "The RP2354 reads the voltage at each port and at the charging input.",
        label: "Voltage sensing connections on the RP2354.",
      },
      {
        key: "controls",
        name: "Controls",
        text: "The button, the 6 lights and the optional screen.",
        label: "Button, light and screen connections on the RP2354.",
      },
    ],
  },
  usb7206c: {
    title: "USB7206C",
    lead: "The Microchip hub has 6 ports. You get the 5 on the front. The RP2354 gets the 6th, so the host can talk to IasisOS over the same cable.",
    groups: [
      {
        key: "devices",
        name: "Ports",
        text: "Each socket has a USB 2 pair and separate pairs for 10 Gbps data.",
        label: "The 5 device ports' data lines at the USB7206C.",
      },
      {
        key: "host",
        name: "Host",
        text: "All 5 ports share this 10 Gbps link.",
        label: "The host link's data lines at the USB7206C.",
      },
      {
        key: "rp2354",
        name: "RP2354",
        text: "USB for host commands, I²C for hub configuration.",
        label: "The RP2354's USB and I²C lines at the USB7206C.",
      },
    ],
  },
};

export function ChipSection({ chip }: { chip: keyof typeof chips }) {
  const { title, lead, groups } = chips[chip];
  const [lit, setLit] = useState(groups[0].key);
  const group = groups.find(({ key }) => key === lit) ?? groups[0];
  return (
    <SplitSection
      aria-labelledby={`${chip}-title`}
      bleed
      aside={
        <Stage
          scene={chip}
          state={lit}
          label={group.label}
          className="aspect-square w-full md:aspect-auto md:min-h-[30rem]"
        />
      }
    >
      <h2 id={`${chip}-title`}>{title}</h2>
      <Lead>{lead}</Lead>
      <div className="flex flex-col gap-3">
        <ToggleGroup
          variant="outline"
          spacing={0}
          value={[lit]}
          onValueChange={([key]) => key && setLit(key)}
          aria-label={`${title} pins`}
        >
          {groups.map(({ key, name }) => (
            <ToggleGroupItem key={key} value={key}>
              {name}
            </ToggleGroupItem>
          ))}
        </ToggleGroup>
        {/* Every note shares one cell, so the tallest sets the height and switching shifts nothing. */}
        <div className="grid text-sm text-muted-foreground">
          {groups.map(({ key, text }) => (
            <p key={key} className={cn("col-start-1 row-start-1", key !== lit && "invisible")}>
              {text}
            </p>
          ))}
        </div>
      </div>
    </SplitSection>
  );
}
