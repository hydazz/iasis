import { useFrame } from "@react-three/fiber";
import { useMemo } from "react";

import {
  corners,
  type Direction,
  SceneCanvas,
  type SceneProps,
  useCamera,
  useTimeline,
} from "./canvas";
import { type Hub, useHub } from "./hub";
import { mix, smooth, span } from "./motion";

const from: Direction = [0.354, 0.423, 0.834];

function HubView({
  hub,
  element,
  spin,
}: Pick<SceneProps, "element"> & { hub: Hub; spin: boolean }) {
  const frame = useMemo(() => corners(hub.group), [hub]);
  useCamera(element, frame, from, 0.84, spin ? "spin" : "follow");
  return <primitive object={hub.group} />;
}

export function Showcase({
  name,
  active,
  still,
  element,
}: SceneProps & { name: "case" | "clear" }) {
  const clear = name === "clear";
  const hub = useHub(name);
  return (
    <SceneCanvas
      running={clear && active && !still}
      shadow={
        clear
          ? { scale: 0.45, far: 0.05, opacity: 0.45 }
          : { scale: 0.5, far: 0.05, opacity: 0.9, blur: 3 }
      }
      floor={null}
    >
      <HubView hub={hub} element={element} spin={clear} />
    </SceneCanvas>
  );
}

const front: Direction = [0, 0.32, 1];
// Seconds until the brightness request lands.
const request = [1, 1.6] as const;

function Lights({ still, seen, element }: SceneProps) {
  const hub = useHub("case");
  const frame = useMemo(() => corners(hub.group), [hub]);
  useCamera(element, frame, front, 0.96);
  const clock = useTimeline({ still, seen }, request[1] + 0.2, request[1]);
  useFrame((_, delta) => {
    hub.shell.emissive.setScalar(mix(1, 0.25, smooth(span(clock(delta), ...request))));
  });
  return <primitive object={hub.group} />;
}

export function LightsScene(props: SceneProps) {
  return (
    <SceneCanvas
      running={props.active && !props.still}
      shadow={{ scale: 0.5, far: 0.05, opacity: 0.9, blur: 3 }}
      floor={0.01}
    >
      <Lights {...props} />
    </SceneCanvas>
  );
}
