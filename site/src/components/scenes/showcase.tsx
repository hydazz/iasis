import { useFrame, useThree } from "@react-three/fiber";
import { useEffect, useMemo } from "react";

import {
  corners,
  type Direction,
  SceneCanvas,
  type SceneProps,
  useCamera,
  useTimeline,
} from "./canvas";
import { light, useHub } from "./hub";
import { mix, smooth, span } from "./motion";

// Firmware rainbow order, with the status light last.
const rainbow = [light.red, light.amber, light.green, light.cyan, light.blue, light.purple];

const from: Direction = [0.354, 0.423, 0.834];

function Hero({ element, onReady }: SceneProps) {
  const hub = useHub("case", { physical: true });
  const frame = useMemo(() => corners(hub.group), [hub]);
  useCamera(element, frame, from, 0.84);
  const invalidate = useThree((state) => state.invalidate);
  useEffect(() => {
    rainbow.forEach((colour, i) => hub.lights?.set(i, colour, 0.9));
    hub.lights?.paint();
    invalidate();
    return () => hub.dispose();
  }, [hub, invalidate]);
  useEffect(() => onReady(), [onReady]);
  return <primitive object={hub.group} />;
}

export function HeroScene(props: SceneProps) {
  return (
    <SceneCanvas shadow={{ scale: 0.5, far: 0.05, opacity: 0.9, blur: 3 }} floor={null}>
      <Hero {...props} />
    </SceneCanvas>
  );
}

function Clear({ element, onReady }: SceneProps) {
  const hub = useHub("clear");
  const frame = useMemo(() => corners(hub.group), [hub]);
  useCamera(element, frame, from, 0.84, "spin");
  useEffect(() => () => hub.dispose(), [hub]);
  useEffect(() => onReady(), [onReady]);
  return <primitive object={hub.group} />;
}

export function ClearScene(props: SceneProps) {
  return (
    <SceneCanvas
      running={props.active && !props.still}
      shadow={{ scale: 0.45, far: 0.05, opacity: 0.45 }}
      floor={null}
    >
      <Clear {...props} />
    </SceneCanvas>
  );
}

const front: Direction = [0, 0.32, 1];
// Seconds until the brightness request lands.
const request = [1, 1.6] as const;

function Lights({ still, seen, element, onReady }: SceneProps) {
  const hub = useHub("case", { physical: true });
  const frame = useMemo(() => corners(hub.group), [hub]);
  useCamera(element, frame, front, 0.96);
  useEffect(() => () => hub.dispose(), [hub]);
  useEffect(() => onReady(), [onReady]);
  const clock = useTimeline({ still, seen }, request[1] + 0.2, request[1]);
  useFrame((_, delta) => {
    const level = mix(0.5, 0.125, smooth(span(clock(delta), ...request)));
    for (let i = 0; i < 6; i++) hub.lights?.set(i, light.green, level);
    hub.lights?.paint();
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
