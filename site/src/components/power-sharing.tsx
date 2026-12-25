import { Plug, Unplug } from "lucide-react";
import { useState } from "react";

import { GuideLink } from "@/components/guide-link";
import { Lead, SplitSection } from "@/components/page-section";
import { Progress } from "@/components/ui/progress";
import { Terminal } from "@/components/ui/terminal";
import { Toggle } from "@/components/ui/toggle";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { guides } from "@/content";

const budget = 86;
const portMax = 80;
const policies = [
  { label: "Automatic", option: "--auto" },
  { label: "Priority", option: "--priority", watts: 45 },
  { label: "Limit", option: "--limit", watts: 10 },
] as const;
type Policy = (typeof policies)[number];

// Show how the budget splits with every connected device asking for its full share.
function shares(connected: boolean[], policy: Policy) {
  const count = connected.filter(Boolean).length;
  const equal = count ? Math.min(portMax, budget / count) : 0;
  let second = equal;
  if (policy.option === "--priority") second = Math.max(equal, policy.watts);
  if (policy.option === "--limit") second = Math.min(equal, policy.watts);
  const other = connected[1] && count > 1 ? (budget - second) / (count - 1) : equal;
  return connected.map((on, i) => (on ? Math.floor((i === 1 ? second : other) * 10) / 10 : 0));
}

export function PowerSharing() {
  const [connected, setConnected] = useState([true, true, true, false, false]);
  const [policy, setPolicy] = useState<Policy>(policies[0]);
  const args = policy.option === "--auto" ? policy.option : `${policy.option} ${policy.watts}`;

  return (
    <SplitSection
      aria-labelledby="sharing-title"
      aside={
        <figure className="flex w-full flex-col gap-5">
          <figcaption className="flex flex-wrap justify-between gap-x-3 text-sm">
            <span className="text-muted-foreground">Port power budget</span>
            <span>{budget} W</span>
          </figcaption>
          <div
            aria-live="polite"
            className="grid grid-cols-[auto_1fr_4rem] items-center gap-x-3 gap-y-2 text-sm tabular-nums"
          >
            {shares(connected, policy).map((watts, i) => (
              <div key={i} className="col-span-3 grid grid-cols-subgrid items-center">
                <Toggle
                  variant="outline"
                  pressed={connected[i]}
                  aria-label={`Device connected to port ${i + 1}`}
                  onPressedChange={(pressed) =>
                    setConnected(connected.map((on, index) => (index === i ? pressed : on)))
                  }
                >
                  {connected[i] ? <Plug /> : <Unplug />}
                  Port {i + 1}
                </Toggle>
                <Progress
                  value={watts}
                  max={budget}
                  aria-label={`Port ${i + 1} share`}
                  aria-valuetext={`${watts} W`}
                />
                <span className="text-right">{watts} W</span>
              </div>
            ))}
          </div>
        </figure>
      }
    >
      <h2 id="sharing-title">Power Sharing</h2>
      <Lead>
        Iasis shares power according to demand. Try giving port 2 priority up to 45 W or limiting it
        to 10 W.
      </Lead>
      <GuideLink href={guides.power}>Port Power</GuideLink>
      <ToggleGroup
        variant="outline"
        spacing={0}
        aria-label="Port 2 power policy"
        value={[policy.option]}
        onValueChange={([option]) => {
          const next = policies.find((item) => item.option === option);
          if (next) setPolicy(next);
        }}
      >
        {policies.map(({ label, option }) => (
          <ToggleGroupItem key={option} value={option}>
            {label}
          </ToggleGroupItem>
        ))}
      </ToggleGroup>
      <Terminal title="Port 2" prompt command={`iasis port policy 2 ${args}`} />
    </SplitSection>
  );
}
