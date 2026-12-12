import { Euler, Group, type Object3D, Quaternion, Vector3, Vector4 } from "three";

import { type Hub, portX } from "./hub";
import {
  Cable,
  Device,
  type DeviceKind,
  Fan,
  footprint,
  type Inflatable,
  type Kit,
  Laptop,
  plug,
  plugTail,
  type Pose,
  seat,
} from "./objects";

export type Spot = {
  kind: DeviceKind | "laptop" | "fan";
  colour: string;
  // Zero-based port index.
  port: number;
  // Table coordinates (x, z) and yaw in radians.
  at: readonly [number, number, number];
};

// Scale the devices down to keep all 5 ports visible.
export const deviceScale = 0.62;
const plugScale = 0.85;

// The middle gap carries 2 cables.
const lane = 0.028;
const lanes = 0.04;

// top is the Z coordinate of the edge nearest the hub, in metres.
export function row(devices: readonly { kind: DeviceKind; colour: string }[], top = 0.18): Spot[] {
  const middle = Math.floor(devices.length / 2) - 1;
  const widths = devices.map(({ kind }) => footprint(kind).width * deviceScale);
  const edges = [0];
  for (let i = 1; i < devices.length; i++)
    edges.push(edges[i - 1] + widths[i - 1] + (i - 1 === middle ? lanes : lane));
  const shift =
    (portX[middle] + portX[middle + 1]) / 2 - (edges[middle] + widths[middle] + lanes / 2);
  return devices.map(({ kind, colour }, i) => ({
    kind,
    colour,
    port: i,
    at: [
      edges[i] + widths[i] / 2 + shift,
      top + (footprint(kind).length * deviceScale) / 2,
      0,
    ] as const,
  }));
}

const colours = {
  ready: [0, 0, 0],
  white: [1, 1, 1],
  purple: [0.77, 0.04, 1],
} as const;

// Each sixth of the panel map holds one LED. Keep the exported colour for
// ready ports and the status LED. Other signals retain the white centre.
const portEmission = /* glsl */ `
  #include <emissivemap_fragment>
  int port = int(vEmissiveMapUv.x * 6.0);
  if (port < 5) {
    vec4 led = portLights[port];
    if (led.rgb != vec3(0.0)) {
      vec3 glow = totalEmissiveRadiance;
      float centre = min(min(glow.r, glow.g), glow.b);
      totalEmissiveRadiance = mix(vec3(centre), vec3(max3(glow)), led.rgb);
    }
    totalEmissiveRadiance *= led.a;
  }
`;

type Placed = {
  light: (colour: keyof typeof colours, level?: number) => void;
  device: Inflatable;
  cable: Cable;
  plug: Group;
  start: Vector3;
  home: Vector3;
  turn: Quaternion;
};

const out = new Vector3(0, 0, 1);
const resting = new Vector3();
const backward = new Vector3(0, 0, -1);
const socket = new Vector3();
const direction = new Vector3();
const top = new Vector3();
const across = new Vector3();
const toward = new Vector3();
const down = new Vector3();
const pose = (): Pose => ({ at: new Vector3(), heading: new Vector3() });
const lying = [pose(), pose(), pose(), pose(), pose()];
const sitting = [pose(), pose(), pose()];
const clearance = 0.012;
const drop = 0.02;

export function leave(tail: Vector3, heading: Vector3, [first, second]: Pose[]) {
  first.at.copy(tail);
  first.heading.copy(heading);
  second.at.copy(tail).addScaledVector(heading, drop).setY(0);
  second.heading.copy(heading);
}

export class Bench {
  readonly group = new Group();
  readonly devices: Placed[];
  readonly roots: Object3D[];

  constructor(kit: Kit, hub: Hub, spots: readonly Spot[]) {
    const lights = portX.map(() => new Vector4(0, 0, 0, 0));
    hub.shell.onBeforeCompile = (shader) => {
      shader.uniforms.portLights = { value: lights };
      shader.fragmentShader =
        "uniform vec4 portLights[5];\n" +
        shader.fragmentShader.replace("#include <emissivemap_fragment>", portEmission);
    };
    this.devices = spots.map((spot) => {
      const device =
        spot.kind === "laptop"
          ? new Laptop(kit, spot.colour)
          : spot.kind === "fan"
            ? new Fan(kit, spot.colour)
            : new Device(kit, spot.kind, spot.colour);
      const port = hub.port(spot.port, new Vector3());
      const hubPlug = plug(kit);
      seat(hubPlug, port, backward);
      const devicePlug = plug(kit);
      devicePlug.scale.setScalar(plugScale);
      const cable = new Cable(kit);
      this.group.add(device.root, hubPlug, devicePlug, cable.mesh);
      const turn = new Quaternion().setFromEuler(
        new Euler(device.sits ? 0 : -Math.PI / 2, spot.at[2], 0, "YXZ"),
      );
      return {
        device,
        light: (colour, level = 1) => {
          const [r, g, b] = colours[colour];
          lights[spot.port].set(r, g, b, level);
        },
        cable,
        plug: devicePlug,
        start: port.clone().addScaledVector(out, plugTail),
        home: new Vector3(spot.at[0], 0, spot.at[1]),
        turn,
      };
    });
    this.roots = this.devices.map(({ device }) => device.root);
    for (let i = 0; i < this.devices.length; i++) this.rest(i);
  }

  rest(i: number) {
    const { device, cable, plug: devicePlug, start, home, turn } = this.devices[i];
    const size = deviceScale;
    const position = resting.copy(home).setY(device.lowest(turn) * size);
    device.root.position.copy(position);
    device.root.quaternion.copy(turn);
    device.root.scale.setScalar(size);
    socket.copy(device.socket).multiplyScalar(size).applyQuaternion(turn).add(position);
    direction.copy(device.socketDirection).applyQuaternion(turn);
    seat(devicePlug, socket, direction);
    const poses = device.sits ? sitting : lying;
    leave(start, out, poses);
    const last = poses[poses.length - 1];
    last.at.copy(socket).addScaledVector(direction, -plugTail * plugScale);
    last.heading.copy(direction);
    if (!device.sits) {
      top.copy(direction).setY(0).normalize();
      down.copy(top).negate();
      across.set(-top.z, 0, top.x);
      if (across.dot(toward.subVectors(start, position)) < 0) across.negate();
      const length = device.socket.length() * size;
      const side = device.half * size + clearance;
      const [, , alongside, beside] = lying;
      alongside.at
        .copy(position)
        .addScaledVector(across, side)
        .addScaledVector(top, length + 0.004)
        .setY(0);
      alongside.heading.copy(down);
      beside.at
        .copy(position)
        .addScaledVector(across, side)
        .addScaledVector(top, -length * 0.15)
        .setY(0);
      beside.heading.copy(down);
    }
    cable.route(poses);
  }
}
