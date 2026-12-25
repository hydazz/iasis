import { useFrame, useThree } from "@react-three/fiber";
import { useEffect, useMemo, useRef } from "react";

import { Bench, type Spot } from "./bench";
import { corners, type Direction, SceneCanvas, type SceneProps, useCamera } from "./canvas";
import { portX, useHub } from "./hub";
import { clamp01 } from "./motion";
import { Fan, Kit } from "./objects";

// The fan is the only thing on the bench.
const port = 2;
const spots: Spot[] = [{ kind: "fan", colour: "#92d5b6", port, at: [portX[port], 0.205, -0.12] }];

const from: Direction = [0, 0.75, 1];

function Port({ state, still, element }: SceneProps) {
  const hub = useHub("case");
  const rig = useMemo(() => {
    const kit = new Kit();
    const bench = new Bench(kit, hub, spots);
    const fan = bench.devices[0].device;
    if (!(fan instanceof Fan)) throw new Error("Port 3 has no fan");
    const frame = corners(
      hub.group,
      ...bench.roots,
      ...bench.devices.map(({ cable }) => cable.mesh),
    );
    return { kit, bench, fan, frame };
  }, [hub]);
  useCamera(element, rig.frame, from);
  useEffect(() => () => rig.kit.dispose(), [rig]);

  // Off and broken aren't numbers.
  const volts = Number(state) || 0;
  const broken = state === "broken";
  const invalidate = useThree((three) => three.invalidate);
  useEffect(() => {
    if (!broken) return undefined;
    rig.fan.burst();
    // Without motion, show where the pieces end up.
    if (still) for (let i = 0; i < 180; i++) rig.fan.fall(1 / 60);
    return () => rig.fan.mend();
  }, [rig, broken, still]);
  useEffect(() => invalidate());

  const blades = useRef({ angle: 0, speed: still ? 0 : 1 });
  useFrame((_, delta) => {
    const { bench, fan } = rig;
    const spinning = blades.current;
    if (still || broken) spinning.speed = 0;
    else {
      // Spin-down takes longer than spin-up.
      const settle = volts ? 0.45 : 1.3;
      spinning.speed += (volts / 5 - spinning.speed) * (1 - Math.exp(-delta / settle));
      spinning.angle += spinning.speed * 15 * Math.min(delta, 0.1);
    }
    if (!broken) fan.spin(spinning.angle, spinning.speed, clamp01((volts - 7) / 5));
    else if (!still) fan.fall(Math.min(delta, 0.05));

    const [{ light }] = bench.devices;
    if (broken) light("red");
    else light("cyan", volts ? 0.8 : 0);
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
