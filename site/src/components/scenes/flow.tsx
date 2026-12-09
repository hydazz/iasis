import { useFrame } from "@react-three/fiber";
import { useEffect, useMemo } from "react";
import { Group, Vector3 } from "three";

import { Bench, deviceScale, leave, row, type Spot } from "./bench";
import {
  corners,
  type Direction,
  SceneCanvas,
  type SceneProps,
  useCamera,
  useTimeline,
} from "./canvas";
import { type Hub, light, pulsing, useHub } from "./hub";
import { span } from "./motion";
import {
  Cable,
  Kit,
  Laptop,
  plug,
  plugTail,
  type Pose,
  powerSupply,
  Pulse,
  router,
  seat,
  Snooze,
} from "./objects";
import { setupScreens } from "./screens";

export type Flow = "internet" | "power";

type Layout = {
  devices: Spot[];
  // Table coordinates (x, z) and yaw in radians.
  computer: readonly [number, number, number];
  port: "left" | "right";
  sleeper: readonly [number, number, number];
  from: Direction;
};

const layouts: Record<Flow, Layout> = {
  internet: {
    devices: row(
      [
        { kind: "phone", colour: "#92d5b6" },
        { kind: "tablet", colour: "#f4a7bd" },
        { kind: "phone", colour: "#f2cd5c" },
        { kind: "mini", colour: "#9fc5ec" },
      ],
      0.17,
    ),
    computer: [0.2, -0.2, -0.45],
    port: "left",
    sleeper: [-0.2, -0.12, 0.35],
    from: [0, 0.85, 1],
  },
  power: {
    devices: row([
      { kind: "phone", colour: "#c3b3f3" },
      { kind: "mini", colour: "#9fc5ec" },
      { kind: "phone", colour: "#92d5b6" },
      { kind: "tablet", colour: "#f2cd5c" },
      { kind: "phone", colour: "#f4a7bd" },
    ]),
    computer: [0.21, -0.2, -0.45],
    port: "left",
    sleeper: [-0.21, -0.14, 1.3],
    from: [0, 0.85, 1],
  },
};

const sharingScreens = [2, 3, 2, 3];
const restored = [0.62, 0.38, 0.5, 0.27, 0.45];
const rest = 6;

const into = new Vector3(0, 0, 1);
const away = new Vector3(0, 0, -1);
const socket = new Vector3();
const direction = new Vector3();
const leaving = new Vector3();
const upstream = new Vector3();
const pose = (): Pose => ({ at: new Vector3(), heading: new Vector3() });
const linkPath = [pose(), pose(), pose(), pose()];

type Rig = ReturnType<typeof build>;

function build(hub: Hub, flow: Flow, layout: Layout) {
  const kit = new Kit();
  const bench = new Bench(kit, hub, layout.devices);
  const pulse = new Pulse(kit, flow === "internet" ? "#3b82f6" : "#f59e0b");
  const computer = new Laptop(kit, "#d4d6da", { port: layout.port, metal: true });
  computer.root.scale.setScalar(deviceScale);
  const hubPlug = plug(kit);
  const computerPlug = plug(kit);
  computerPlug.scale.setScalar(0.85);
  // Cable UVs run from host to hub so the bands travel downstream.
  const link = new Cable(kit);
  const cables = [link, ...bench.devices.map(({ cable }) => cable)];
  for (const cable of flow === "internet" ? cables : [link]) cable.mesh.material = pulse.material;
  bench.devices.forEach(({ device }, i) =>
    device.show(
      flow === "internet"
        ? setupScreens[sharingScreens[i]]
        : { show: "logo", progress: restored[i] },
    ),
  );
  const sleeper = flow === "internet" ? router(kit) : { group: powerSupply(kit), lamp: null };
  const snooze = new Snooze(kit);
  snooze.group.position.set(0.02, flow === "internet" ? 0.1 : 0.05, 0);
  sleeper.group.add(snooze.group);
  const [x, z, angle] = layout.computer;
  computer.root.position.set(x, 0, z);
  computer.root.rotation.y = angle;
  const [sx, sz, sangle] = layout.sleeper;
  sleeper.group.position.set(sx, 0, sz);
  sleeper.group.rotation.y = sangle;
  const group = new Group();
  group.add(bench.group, computer.root, hubPlug, computerPlug, link.mesh, sleeper.group);
  return {
    kit,
    bench,
    pulse,
    computer,
    hubPlug,
    computerPlug,
    link,
    sleeper: sleeper.group,
    lamp: sleeper.lamp,
    snooze,
    group,
    cables,
  };
}

function connect(rig: Rig, hub: Hub) {
  const { computer } = rig;
  computer.root.updateMatrixWorld();
  socket.copy(computer.socket).applyMatrix4(computer.root.matrixWorld);
  direction.copy(computer.socketDirection).applyQuaternion(computer.root.quaternion);
  seat(rig.computerPlug, socket, direction);
  leaving.copy(direction).negate();
  leave(socket.addScaledVector(direction, -plugTail * 0.85), leaving, linkPath);
  hub.upstream(upstream);
  seat(rig.hubPlug, upstream, into);
  const [, , landed, last] = linkPath;
  last.at.copy(upstream).addScaledVector(away, plugTail);
  last.heading.copy(into);
  landed.at.copy(last.at).addScaledVector(away, 0.02).setY(0);
  landed.heading.copy(into);
  rig.link.route(linkPath);
}

function FlowRig({ flow, still, seen, element, onReady }: SceneProps & { flow: Flow }) {
  const hub = useHub("case");
  const layout = layouts[flow];
  const rig = useMemo(() => build(hub, flow, layout), [hub, flow, layout]);
  const frame = useMemo(() => {
    connect(rig, hub);
    rig.snooze.update(2.6);
    return corners(
      hub.group,
      ...rig.bench.roots,
      ...rig.cables.map(({ mesh }) => mesh),
      rig.computer.root,
      rig.sleeper,
    );
  }, [rig, hub]);
  useCamera(element, frame, layout.from);
  useEffect(
    () => () => {
      rig.kit.dispose();
      hub.dispose();
    },
    [rig, hub],
  );
  useEffect(() => onReady(), [onReady]);

  const clock = useTimeline({ still, seen }, Infinity, rest);
  useFrame((_, delta) => {
    const time = clock(delta);
    const { bench, computer, pulse, lamp, snooze } = rig;
    computer.show({ show: "app" });
    for (let i = 0; i < bench.devices.length; i++) {
      if (flow === "power") hub.lights?.set(i, light.purple, pulsing(time));
      else hub.lights?.set(i, light.green, 0.5);
    }
    hub.lights?.set(5, light.green, 0.5);
    hub.lights?.paint();
    pulse.update(time);
    snooze.update(time);
    lamp?.color
      .setRGB(1, 0.53, 0.025)
      .multiplyScalar(0.15 + 0.35 * span(Math.sin(time * 1.4), -1, 1));
  });

  return (
    <>
      <primitive object={hub.group} />
      <primitive object={rig.group} />
    </>
  );
}

export function FlowScene({ flow, ...props }: SceneProps & { flow: Flow }) {
  return (
    <SceneCanvas running={props.active && !props.still}>
      <FlowRig flow={flow} {...props} />
    </SceneCanvas>
  );
}
