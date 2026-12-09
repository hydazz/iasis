import { useFrame, useThree } from "@react-three/fiber";
import { useEffect, useMemo, useRef } from "react";

import { Bench, row, type Spot } from "./bench";
import {
  corners,
  type Direction,
  SceneCanvas,
  type SceneProps,
  useCamera,
  useTimeline,
} from "./canvas";
import { light, pulsing, useHub } from "./hub";
import { Fan, Kit } from "./objects";
import type { ScreenState } from "./screens";

const fanPort = 2;

// The fan takes the middle slot, nearer the hub than the devices.
const spots: Spot[] = row([
  { kind: "tablet", colour: "#f2cd5c" },
  { kind: "phone", colour: "#c3b3f3" },
  { kind: "mini", colour: "#92d5b6" },
  { kind: "phone", colour: "#f4a7bd" },
  { kind: "mini", colour: "#9fc5ec" },
]).map((spot) =>
  spot.port === fanPort ? { ...spot, kind: "fan", at: [spot.at[0], 0.205, -0.12] } : spot,
);

// Restore progress when the scene starts, and seconds to finish.
const restores = [
  [0.34, 150],
  [0.58, 110],
  [0, 0],
  [0.21, 170],
  [0.46, 130],
] as const;
const rest = 20;

const from: Direction = [0, 0.75, 1];

function Port({ state, still, seen, element, onReady }: SceneProps) {
  const hub = useHub("case");
  const rig = useMemo(() => {
    const kit = new Kit();
    const bench = new Bench(kit, hub, spots);
    const fan = bench.devices[fanPort].device;
    if (!(fan instanceof Fan)) throw new Error("Port 3 has no fan");
    const frame = corners(
      hub.group,
      ...bench.roots,
      ...bench.devices.map(({ cable }) => cable.mesh),
    );
    return { kit, bench, fan, frame };
  }, [hub]);
  useCamera(element, rig.frame, from);
  useEffect(
    () => () => {
      rig.kit.dispose();
      hub.dispose();
    },
    [rig, hub],
  );
  useEffect(() => onReady(), [onReady]);

  const on = useRef(state !== "off");
  const invalidate = useThree((three) => three.invalidate);
  useEffect(() => {
    on.current = state !== "off";
    invalidate();
  }, [state, invalidate]);

  const clock = useTimeline({ still, seen }, Infinity, rest);
  const blades = useRef({ angle: 0, speed: still ? 0 : 1 });
  useFrame((_, delta) => {
    const { bench, fan } = rig;
    const time = clock(delta);
    const spinning = blades.current;
    if (still) spinning.speed = 0;
    else {
      // Spin-down takes longer than spin-up.
      const settle = on.current ? 0.45 : 1.3;
      spinning.speed += ((on.current ? 1 : 0) - spinning.speed) * (1 - Math.exp(-delta / settle));
      spinning.angle += spinning.speed * 15 * Math.min(delta, 0.1);
    }
    fan.spin(spinning.angle, spinning.speed);

    bench.devices.forEach(({ device }, i) => {
      if (i === fanPort) {
        hub.lights?.set(i, light.white, on.current ? 0.32 : 0);
        return;
      }
      const [start, seconds] = restores[i];
      const progress = start + time / seconds;
      const screen: ScreenState = progress < 1 ? { show: "logo", progress } : { show: "hello" };
      device.show(screen);
      if (progress < 1) hub.lights?.set(i, light.purple, pulsing(time));
      else hub.lights?.set(i, light.green, 0.5);
    });
    hub.lights?.set(5, light.green, 0.5);
    hub.lights?.paint();
  });

  return (
    <>
      <primitive object={hub.group} />
      <primitive object={rig.bench.group} />
    </>
  );
}

export function FanScene(props: SceneProps) {
  return (
    <SceneCanvas running={props.active && !props.still}>
      <Port {...props} />
    </SceneCanvas>
  );
}
