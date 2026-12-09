import { useFrame } from "@react-three/fiber";
import { useEffect, useMemo } from "react";

import { Bench, row, type Spot } from "./bench";
import {
  corners,
  type Direction,
  SceneCanvas,
  type SceneProps,
  useCamera,
  useTimeline,
} from "./canvas";
import { light, useHub } from "./hub";
import { smooth, span, springOut } from "./motion";
import { Kit } from "./objects";
import { type ScreenState, setupScreens } from "./screens";

const spots: Spot[] = row([
  { kind: "tablet", colour: "#9fc5ec" },
  { kind: "mini", colour: "#f2cd5c" },
  { kind: "tablet", colour: "#c3b3f3" },
  { kind: "mini", colour: "#f4a7bd" },
  { kind: "tablet", colour: "#92d5b6" },
]);

// Seconds for each iPad's restart: screen on, Hello. They come back at slightly different times.
const restarts = [
  [0.3, 1.75],
  [0.45, 2],
  [0.25, 1.85],
  [0.5, 2.1],
  [0.35, 1.9],
] as const;
// Language and region, activation, enrollment.
const squeezes = [2.6, 3.9, 5.2];
const leave = 0.24;
const travel = 0.55;
const length = 6.6;
// Reduced motion shows the iPads at enrollment.
const rest = length;

const from: Direction = [0, 0.95, 1];

// Negative on the rebound.
function squeeze(time: number) {
  let amount = 0;
  for (const at of squeezes) {
    if (time < at) break;
    amount =
      time < at + 0.26
        ? smooth(span(time, at, at + 0.26))
        : 1 - springOut(span(time, at + 0.26, at + 0.62));
  }
  return amount;
}

function screen(time: number, i: number, steps: number): ScreenState {
  const [on, hello] = restarts[i];
  if (time < on) return { show: "off" };
  if (time < hello) return { show: "logo", progress: smooth(span(time, on + 0.15, hello - 0.1)) };
  return setupScreens[steps];
}

function Activation({ still, seen, element, onReady }: SceneProps) {
  const hub = useHub("case");
  const rig = useMemo(() => {
    const kit = new Kit();
    const bench = new Bench(kit, hub, spots);
    const frame = corners(
      hub.group,
      ...bench.roots,
      ...bench.devices.map(({ cable }) => cable.mesh),
    );
    return { kit, bench, frame };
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

  const clock = useTimeline({ still, seen }, length, rest);
  useFrame((_, delta) => {
    const { bench } = rig;
    const time = clock(delta);

    const pressed = squeeze(time);
    hub.group.scale.set(1 + pressed * 0.05, 1 - pressed * 0.17, 1 + pressed * 0.05);

    let steps = 0;
    let along = -1;
    let gulp = 0;
    for (const at of squeezes) {
      const arrive = at + leave + travel;
      if (time >= arrive) {
        steps += 1;
        gulp = Math.sin(Math.PI * span(time, arrive, arrive + 0.4));
      } else if (time > at + leave) {
        along = span(time, at + leave, arrive);
      }
    }
    const swell = along < 0 ? 0 : 1.3 * Math.sin(along * Math.PI) ** 0.5;
    bench.devices.forEach(({ device, cable }, i) => {
      cable.swell(along, swell);
      device.inflate(0.22 * gulp);
      bench.rest(i);
      device.show(screen(time, i, steps));
      hub.lights?.set(i, light.green, 0.5 + pressed * 0.5);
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

export function ActivationScene(props: SceneProps) {
  return (
    <SceneCanvas running={props.active && !props.still}>
      <Activation {...props} />
    </SceneCanvas>
  );
}
