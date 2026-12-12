import { useFrame } from "@react-three/fiber";
import { useEffect, useMemo, useRef } from "react";
import { Box3, Vector3 } from "three";

import { Bench, row, type Spot } from "./bench";
import {
  corners,
  type Direction,
  SceneCanvas,
  type SceneProps,
  useCamera,
  useTimeline,
} from "./canvas";
import { pulsing, useHub } from "./hub";
import { Confetti, Kit } from "./objects";

const spots: Spot[] = [
  ...row([
    { kind: "tablet", colour: "#f2cd5c" },
    { kind: "phone", colour: "#f4a7bd" },
    { kind: "phone", colour: "#92d5b6" },
    { kind: "mini", colour: "#c3b3f3" },
  ]),
  { kind: "laptop", colour: "#9fc5ec", port: 4, at: [0.314, 0.167, 0] },
];

// Seconds for each port: DFU request, restore start, restore done. The Mac on USB 3 finishes
// first.
const steps = [
  [1, 1.9, 8.6],
  [1.1, 2.1, 6.4],
  [1.15, 2, 7.5],
  [1.05, 2.2, 7.9],
  [1, 1.8, 5.3],
] as const;
const last = Math.max(...steps.map(([, , done]) => done));
const length = last + 2.6;
const rest = 6.9;

const from: Direction = [0, 0.75, 1];

function Restore({ still, seen, element }: SceneProps) {
  const hub = useHub("case");
  const rig = useMemo(() => {
    const kit = new Kit();
    const bench = new Bench(kit, hub, spots);
    const confetti = new Confetti(kit);
    bench.group.add(confetti.mesh);
    const box = new Box3().setFromObject(hub.group);
    confetti.tops.push(box);
    const origin = new Vector3(0, box.max.y, 0.01);
    const frame = corners(
      hub.group,
      ...bench.roots,
      ...bench.devices.map(({ cable }) => cable.mesh),
    );
    return { kit, bench, confetti, origin, frame };
  }, [hub]);
  useCamera(element, rig.frame, from);
  useEffect(() => () => rig.kit.dispose(), [rig]);

  const clock = useTimeline({ still, seen }, length, rest);
  const previous = useRef(0);
  useFrame((_, delta) => {
    const { bench, confetti } = rig;
    const time = clock(delta);

    bench.devices.forEach(({ device, light }, i) => {
      const [dfu, start, done] = steps[i];
      if (time < dfu) {
        device.show({ show: "home" });
        light("ready");
      } else if (time < start) {
        device.show({ show: "off" });
        light("white", 0.8 * pulsing(time));
      } else if (time < done) {
        device.show({ show: "logo", progress: (time - start) / (done - start) });
        light("purple", pulsing(time));
      } else {
        device.show({ show: "hello" });
        light("ready");
      }
    });

    if (previous.current < last && time >= last) confetti.burst(rig.origin, 36);
    previous.current = time;
    confetti.update(still ? 0 : delta);
  });

  return (
    <>
      <primitive object={hub.group} />
      <primitive object={rig.bench.group} />
    </>
  );
}

export function RestoreScene(props: SceneProps) {
  return (
    <SceneCanvas running={props.active && !props.still}>
      <Restore {...props} />
    </SceneCanvas>
  );
}
