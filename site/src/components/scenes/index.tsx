import { ActivationScene } from "./activation";
import type { SceneProps } from "./canvas";
import { ChipScene } from "./chip";
import { FanScene } from "./fan";
import { FlowScene } from "./flow";
import { RestoreScene } from "./restore";
import { ClearScene, HeroScene, LightsScene } from "./showcase";

export type SceneName =
  | "hero"
  | "clear"
  | "lights"
  | "rp2354"
  | "usb7206c"
  | "restore"
  | "activation"
  | "sharing"
  | "power"
  | "fan";

export default function Scene({ name, ...props }: SceneProps & { name: SceneName }) {
  if (name === "hero") return <HeroScene {...props} />;
  if (name === "clear") return <ClearScene {...props} />;
  if (name === "lights") return <LightsScene {...props} />;
  if (name === "rp2354" || name === "usb7206c") return <ChipScene name={name} {...props} />;
  if (name === "restore") return <RestoreScene {...props} />;
  if (name === "activation") return <ActivationScene {...props} />;
  if (name === "fan") return <FanScene {...props} />;
  return <FlowScene flow={name === "sharing" ? "internet" : "power"} {...props} />;
}
