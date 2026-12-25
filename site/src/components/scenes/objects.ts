import {
  Box3,
  BoxGeometry,
  BufferAttribute,
  BufferGeometry,
  CanvasTexture,
  CapsuleGeometry,
  CircleGeometry,
  Color,
  CylinderGeometry,
  DoubleSide,
  DynamicDrawUsage,
  Euler,
  ExtrudeGeometry,
  Group,
  InstancedMesh,
  type Material,
  Matrix4,
  Mesh,
  MeshBasicMaterial,
  MeshPhysicalMaterial,
  MeshStandardMaterial,
  type Object3D,
  PlaneGeometry,
  Quaternion,
  RepeatWrapping,
  Shape,
  ShapeGeometry,
  SphereGeometry,
  Sprite,
  SpriteMaterial,
  SRGBColorSpace,
  TorusGeometry,
  Vector3,
} from "three";

import { Screen, type ScreenState } from "./screens";

// Own only scene-local resources. The GLTF cache shares the hub across canvases.
export class Kit {
  private readonly items: { dispose(): void }[] = [];

  keep<T extends { dispose(): void }>(item: T): T {
    this.items.push(item);
    return item;
  }

  readonly plastic = this.keep(
    new MeshPhysicalMaterial({
      color: "#f3f3f1",
      roughness: 0.45,
      clearcoat: 0.25,
      clearcoatRoughness: 0.5,
    }),
  );
  readonly glass = this.keep(
    new MeshStandardMaterial({ color: "#0a0a0c", roughness: 0.14, metalness: 0.2 }),
  );
  readonly metal = this.keep(
    new MeshStandardMaterial({ color: "#c8cbd0", roughness: 0.32, metalness: 0.9 }),
  );

  dispose() {
    for (const item of this.items) item.dispose();
    this.items.length = 0;
  }
}

function roundedRect(w: number, h: number, r: number) {
  const x = -w / 2;
  const y = -h / 2;
  const radius = Math.min(r, w / 2, h / 2);
  const shape = new Shape();
  shape.moveTo(x + radius, y);
  shape.lineTo(x + w - radius, y);
  shape.absarc(x + w - radius, y + radius, radius, -Math.PI / 2, 0, false);
  shape.lineTo(x + w, y + h - radius);
  shape.absarc(x + w - radius, y + h - radius, radius, 0, Math.PI / 2, false);
  shape.lineTo(x + radius, y + h);
  shape.absarc(x + radius, y + h - radius, radius, Math.PI / 2, Math.PI, false);
  shape.lineTo(x, y + radius);
  shape.absarc(x + radius, y + radius, radius, Math.PI, Math.PI * 1.5, false);
  return shape;
}

// Screen UVs cover the front face (+Z).
function panel(w: number, h: number, r: number) {
  const geometry = new ShapeGeometry(roundedRect(w, h, r), 10);
  const position = geometry.getAttribute("position");
  const uv = geometry.getAttribute("uv");
  for (let i = 0; i < uv.count; i++) {
    uv.setXY(i, position.getX(i) / w + 0.5, position.getY(i) / h + 0.5);
  }
  return geometry;
}

// Width and height lie in XY. Depth runs along Z.
function slab(w: number, h: number, d: number, r: number, edge: number) {
  const depth = 1e-5;
  const geometry = new ExtrudeGeometry(roundedRect(w - edge * 2, h - edge * 2, r - edge), {
    depth,
    bevelEnabled: true,
    bevelThickness: d / 2,
    bevelSize: edge,
    bevelSegments: 6,
    curveSegments: 10,
  });
  geometry.translate(0, 0, -depth / 2);
  return geometry;
}

export type DeviceKind = "phone" | "tablet" | "mini";

const deviceSpecs: Record<
  DeviceKind,
  {
    w: number;
    h: number;
    d: number;
    r: number;
    edge: number;
    display: number;
    px: [number, number];
  }
> = {
  phone: {
    w: 0.0715,
    h: 0.147,
    d: 0.0078,
    r: 0.011,
    edge: 0.0028,
    display: 0.0042,
    px: [196, 404],
  },
  tablet: {
    w: 0.1795,
    h: 0.2486,
    d: 0.007,
    r: 0.012,
    edge: 0.003,
    display: 0.0098,
    px: [330, 460],
  },
  mini: {
    w: 0.1348,
    h: 0.1955,
    d: 0.0063,
    r: 0.011,
    edge: 0.0028,
    display: 0.0078,
    px: [304, 444],
  },
};

export function footprint(kind: DeviceKind) {
  const { w, h } = deviceSpecs[kind];
  return { width: w, length: h };
}

const puff = 4.2;

export interface Inflatable {
  readonly root: Group;
  // Socket position and insertion direction in device-local coordinates.
  readonly socket: Vector3;
  readonly socketDirection: Vector3;
  readonly half: number;
  readonly sits: boolean;
  inflate(amount: number): void;
  show(state: ScreenState): void;
  // Distance below the origin after rotation, before scene scaling.
  lowest(turn: Quaternion): number;
}

const basis = new Matrix4();

export class Device implements Inflatable {
  readonly root = new Group();
  readonly body = new Group();
  readonly screen: Screen;
  readonly socket = new Vector3();
  readonly socketDirection = new Vector3(0, 1, 0);
  readonly height: number;
  readonly half: number;
  readonly sits = false;
  private readonly extent = new Vector3();
  private readonly width: number;
  private readonly thin: number;
  private readonly thick: number;

  constructor(kit: Kit, kind: DeviceKind, colour: string) {
    const spec = deviceSpecs[kind];
    const thick = spec.d * puff;
    this.height = spec.h;
    this.width = spec.w;
    this.half = spec.w / 2;
    this.thick = thick;
    this.thin = spec.d / thick;
    const material = kit.keep(
      new MeshPhysicalMaterial({
        color: colour,
        roughness: 0.36,
        clearcoat: 0.7,
        clearcoatRoughness: 0.22,
      }),
    );
    this.body.add(new Mesh(kit.keep(slab(spec.w, spec.h, thick, spec.r, spec.edge)), material));
    const glass = new Mesh(
      kit.keep(panel(spec.w - spec.edge * 2, spec.h - spec.edge * 2, spec.r - spec.edge)),
      kit.glass,
    );
    glass.position.z = thick / 2 + 0.00004;
    this.body.add(glass);
    this.screen = kit.keep(new Screen(kind === "phone" ? "phone" : "tablet", ...spec.px));
    const display = new Mesh(
      kit.keep(
        panel(
          spec.w - spec.display * 2,
          spec.h - spec.display * 2,
          Math.max(spec.r - spec.display, 0.002),
        ),
      ),
      kit.keep(new MeshBasicMaterial({ map: this.screen.texture, toneMapped: false })),
    );
    display.position.z = thick / 2 + 0.00012;
    this.body.add(display);
    this.root.add(this.body);
    this.inflate(0);
  }

  inflate(amount: number) {
    const stretch = 0.94 + 0.06 * amount;
    const depth = this.thin + (1 - this.thin) * amount;
    this.body.scale.set(stretch, stretch, depth);
    this.socket.set(0, (-this.height / 2) * stretch, 0);
    this.extent.set(
      (this.width / 2) * stretch,
      (this.height / 2) * stretch,
      (this.thick * depth) / 2,
    );
  }

  show(state: ScreenState) {
    this.screen.show(state);
  }

  lowest(turn: Quaternion) {
    const e = basis.makeRotationFromQuaternion(turn).elements;
    return (
      Math.abs(e[1]) * this.extent.x +
      Math.abs(e[5]) * this.extent.y +
      Math.abs(e[9]) * this.extent.z
    );
  }
}

// Laptop coordinates put the base on y = 0 and the hinge at the back.
export class Laptop implements Inflatable {
  readonly root = new Group();
  readonly screen: Screen;
  readonly socket = new Vector3();
  readonly socketDirection = new Vector3();
  readonly width = 0.304;
  readonly depth = 0.215;
  readonly half = 0.152;
  readonly sits = true;
  private readonly base: Mesh;
  private readonly hinge = new Group();
  private readonly lid: Mesh;
  private readonly baseThick = 0.0113 * 2.6;
  private readonly lidThick = 0.0048 * 2.6;
  private readonly port: -1 | 1;

  constructor(
    kit: Kit,
    colour: string,
    {
      open = 1.84,
      port = "left",
      metal = false,
    }: { open?: number; port?: "left" | "right"; metal?: boolean } = {},
  ) {
    const { width, depth } = this;
    this.port = port === "left" ? -1 : 1;
    const material = kit.keep(
      new MeshPhysicalMaterial({
        color: colour,
        roughness: 0.34,
        metalness: metal ? 0.55 : 0,
        clearcoat: metal ? 0 : 0.6,
        clearcoatRoughness: 0.25,
      }),
    );
    this.base = new Mesh(kit.keep(slab(width, depth, this.baseThick, 0.014, 0.0035)), material);
    this.base.rotation.x = -Math.PI / 2;
    const keys = new Mesh(kit.keep(panel(width * 0.86, depth * 0.38, 0.006)), kit.glass);
    keys.position.set(0, depth * 0.17, this.baseThick / 2 + 0.00005);
    const pad = new Mesh(
      kit.keep(panel(width * 0.4, depth * 0.3, 0.008)),
      kit.keep(new MeshStandardMaterial({ color: "#b9bcc2", roughness: 0.5, metalness: 0.3 })),
    );
    pad.position.set(0, -depth * 0.27, this.baseThick / 2 + 0.00005);
    this.base.add(keys, pad);
    this.lid = new Mesh(
      kit.keep(slab(width, depth * 0.985, this.lidThick, 0.014, 0.003)),
      material,
    );
    this.lid.position.y = (depth * 0.985) / 2;
    const glass = new Mesh(kit.keep(panel(width - 0.007, depth * 0.985 - 0.007, 0.011)), kit.glass);
    glass.position.z = this.lidThick / 2 + 0.00004;
    this.screen = kit.keep(new Screen("laptop", 480, 310));
    const display = new Mesh(
      kit.keep(panel(width - 0.024, depth * 0.985 - 0.03, 0.004)),
      kit.keep(new MeshBasicMaterial({ map: this.screen.texture, toneMapped: false })),
    );
    display.position.set(0, 0.002, this.lidThick / 2 + 0.00012);
    this.lid.add(glass, display);
    this.hinge.add(this.lid);
    this.hinge.rotation.x = Math.PI / 2 - open;
    this.root.add(this.base, this.hinge);
    this.inflate(0);
  }

  inflate(amount: number) {
    const base = 1 / 2.6 + (1 - 1 / 2.6) * amount;
    this.base.scale.z = base;
    this.lid.scale.z = base;
    const height = this.baseThick * base;
    this.base.position.y = height / 2;
    this.hinge.position.set(0, height, -this.depth / 2 + (this.lidThick * base) / 2);
    this.socket.set((this.port * this.width) / 2, height * 0.45, -this.depth / 2 + 0.032);
    this.socketDirection.set(-this.port, 0, 0);
  }

  show(state: ScreenState) {
    this.screen.show(state);
  }

  // Its origin is under the base.
  lowest() {
    return 0;
  }
}

type Debris = {
  part: Object3D;
  parent: Object3D;
  at: Vector3;
  turn: Quaternion;
  // Metres per second as it breaks off, and where it stops tumbling.
  throw: Vector3;
  floor: number;
  flat: Quaternion;
  velocity: Vector3;
  landed: boolean;
};

// One for each blade, clear of the devices on either side.
const throws = [
  [0.09, 0.75, 0.16],
  [-0.03, 0.95, 0.36],
  [-0.09, 0.65, 0.12],
  [0.05, 0.8, 0.42],
] as const;
const tumble = new Vector3(0.8, 0.5, 0.33).normalize();
// Slower than real gravity, so the pieces stay in view.
const gravity = 3;

// A USB desk fan facing +Z, with its base on y = 0.
export class Fan implements Inflatable {
  readonly root = new Group();
  readonly socket = new Vector3(0, 0.007, -0.042);
  readonly socketDirection = new Vector3(0, 0, 1);
  readonly half = 0.058;
  readonly sits = true;
  private readonly rotor = new Group();
  private readonly guard = new Group();
  private readonly blur: MeshBasicMaterial;
  private readonly motor: Mesh;
  private readonly debris: Debris[] = [];
  private readonly clean: Material;
  private readonly soot: Material;

  constructor(kit: Kit, colour: string) {
    const blade = kit.keep(
      new MeshPhysicalMaterial({ color: colour, roughness: 0.4, clearcoat: 0.5 }),
    );
    const base = new Mesh(kit.keep(new CylinderGeometry(0.04, 0.042, 0.014, 40)), kit.plastic);
    base.position.y = 0.007;
    const stem = new Mesh(kit.keep(new CylinderGeometry(0.0055, 0.0065, 0.08, 16)), kit.plastic);
    stem.position.y = 0.054;
    this.clean = kit.plastic;
    this.soot = kit.keep(new MeshStandardMaterial({ color: "#2b2826", roughness: 0.95 }));
    const motor = new Mesh(kit.keep(new CapsuleGeometry(0.016, 0.02, 8, 24)), this.clean);
    this.motor = motor;
    motor.rotation.x = Math.PI / 2;
    motor.position.set(0, 0.105, -0.012);
    const { guard } = this;
    guard.position.y = 0.105;
    const wire = kit.keep(new MeshStandardMaterial({ color: "#e9e9e6", roughness: 0.35 }));
    for (const [radius, z] of [
      [0.058, 0.016],
      [0.058, -0.02],
      [0.034, 0.02],
    ] as const) {
      const ring = new Mesh(kit.keep(new TorusGeometry(radius, 0.0013, 8, 64)), wire);
      ring.position.z = z;
      guard.add(ring);
    }
    const rib = kit.keep(new CylinderGeometry(0.0009, 0.0009, 0.058, 6));
    for (let i = 0; i < 12; i++) {
      const angle = (i / 12) * Math.PI * 2;
      const spoke = new Mesh(rib, wire);
      spoke.position.set(Math.cos(angle) * 0.029, Math.sin(angle) * 0.029, 0.019);
      spoke.rotation.z = angle - Math.PI / 2;
      const side = new Mesh(kit.keep(new CylinderGeometry(0.0009, 0.0009, 0.037, 6)), wire);
      side.position.set(Math.cos(angle) * 0.058, Math.sin(angle) * 0.058, -0.002);
      side.rotation.x = Math.PI / 2;
      guard.add(spoke, side);
    }
    const badge = new Mesh(kit.keep(new CylinderGeometry(0.011, 0.011, 0.004, 32)), kit.plastic);
    badge.rotation.x = Math.PI / 2;
    badge.position.z = 0.021;
    guard.add(badge);
    const hub = new Mesh(kit.keep(new CylinderGeometry(0.009, 0.01, 0.012, 24)), blade);
    hub.rotation.x = Math.PI / 2;
    this.rotor.add(hub);
    const paddle = kit.keep(new SphereGeometry(1, 24, 12));
    for (let i = 0; i < 4; i++) {
      const arm = new Group();
      arm.rotation.z = (i / 4) * Math.PI * 2;
      const leaf = new Mesh(paddle, blade);
      leaf.scale.set(0.025, 0.012, 0.0018);
      leaf.position.x = 0.03;
      leaf.rotation.x = 0.4;
      arm.add(leaf);
      this.rotor.add(arm);
      this.breaks(leaf, arm, new Vector3(...throws[i]), 0.002);
    }
    this.blur = kit.keep(
      new MeshBasicMaterial({ color: colour, transparent: true, opacity: 0, depthWrite: false }),
    );
    const disc = new Mesh(kit.keep(new CircleGeometry(0.054, 48)), this.blur);
    disc.position.z = 0.002;
    this.rotor.add(disc);
    this.rotor.position.z = 0.001;
    guard.add(this.rotor);
    this.root.add(base, stem, motor, guard);
    this.breaks(guard, this.root, new Vector3(0, 0.5, 0.26), 0.022);
  }

  private breaks(part: Object3D, parent: Object3D, velocity: Vector3, floor: number) {
    const flat = new Quaternion().setFromEuler(
      new Euler(-Math.PI / 2, this.debris.length * 1.3, 0, "YXZ"),
    );
    this.debris.push({
      part,
      parent,
      at: part.position.clone(),
      turn: part.quaternion.clone(),
      throw: velocity,
      floor,
      flat,
      velocity: new Vector3(),
      landed: false,
    });
  }

  // speed is 1 at 5 V, and strain is 0 to 1.
  spin(angle: number, speed: number, strain: number) {
    this.rotor.rotation.z = angle;
    this.blur.opacity = 0.32 * Math.min(speed, 1.8);
    this.guard.position.x = Math.sin(angle * 3.1) * 0.0016 * strain;
  }

  burst() {
    this.blur.opacity = 0;
    this.motor.material = this.soot;
    for (const piece of this.debris) {
      this.root.attach(piece.part);
      piece.velocity.copy(piece.throw);
      piece.landed = false;
    }
  }

  fall(delta: number) {
    for (const piece of this.debris) {
      const { part, velocity, floor, flat } = piece;
      velocity.y -= gravity * delta;
      part.position.addScaledVector(velocity, delta);
      if (part.position.y <= floor && velocity.y < 0) {
        part.position.y = floor;
        velocity.multiplyScalar(0.35).setY(-velocity.y);
        piece.landed = true;
      }
      if (piece.landed) part.quaternion.slerp(flat, 1 - Math.exp(-delta * 14));
      else part.rotateOnAxis(tumble, delta * 13);
    }
  }

  mend() {
    this.motor.material = this.clean;
    for (const { part, parent, at, turn } of this.debris) {
      parent.add(part);
      part.position.copy(at);
      part.quaternion.copy(turn);
    }
  }

  inflate() {}

  show() {}

  lowest() {
    return 0;
  }
}

// +Z points into the socket. plugTail is the distance back to the cable.
export const plugTail = 0.022;

export function plug(kit: Kit) {
  const group = new Group();
  const body = new Mesh(kit.keep(slab(0.0105, 0.0058, 0.0165, 0.0029, 0.0019)), kit.plastic);
  body.position.z = -0.0085;
  const relief = new Mesh(kit.keep(new CylinderGeometry(0.0019, 0.0026, 0.0055, 16)), kit.plastic);
  relief.rotation.x = Math.PI / 2;
  relief.position.z = -0.0192;
  const tongue = new Mesh(kit.keep(new BoxGeometry(0.0083, 0.0025, 0.0066)), kit.metal);
  tongue.position.z = 0.0033;
  group.add(body, relief, tongue);
  return group;
}

const up = new Vector3(0, 1, 0);
const forward = new Vector3(0, 0, 1);

export function seat(object: Object3D, at: Vector3, direction: Vector3) {
  object.position.copy(at);
  object.quaternion.setFromUnitVectors(forward, direction);
}

export type Pose = { at: Vector3; heading: Vector3 };

// Samples per stretch between poses, for measuring the cable's length.
const fine = 32;
const maxPoses = 6;
const arm0 = new Vector3();
const arm1 = new Vector3();

function bezier(a: Vector3, b: Vector3, c: Vector3, d: Vector3, t: number, target: Vector3) {
  const u = 1 - t;
  return target
    .copy(a)
    .multiplyScalar(u * u * u)
    .addScaledVector(b, 3 * u * u * t)
    .addScaledVector(c, 3 * u * t * t)
    .addScaledVector(d, t * t * t);
}

// The cable texture runs from the first plug to the last.
export class Cable {
  readonly mesh: Mesh;
  private readonly dense = Array.from({ length: (maxPoses - 1) * fine + 1 }, () => new Vector3());
  private readonly lengths = new Float32Array((maxPoses - 1) * fine + 1);
  private readonly samples: Vector3[];
  private readonly positions: Float32Array;
  private readonly normals: Float32Array;
  private readonly position: BufferAttribute;
  private readonly normal: BufferAttribute;
  private readonly t = new Vector3();
  private readonly n = new Vector3();
  private readonly b = new Vector3();
  private readonly v = new Vector3();
  private swellAt = -1;
  private swellSize = 0;

  constructor(
    kit: Kit,
    private readonly radius = 0.0016,
    private readonly segments = 96,
    private readonly radial = 8,
  ) {
    this.samples = Array.from({ length: segments + 1 }, () => new Vector3());
    const geometry = kit.keep(new BufferGeometry());
    const count = (segments + 1) * (radial + 1);
    this.positions = new Float32Array(count * 3);
    this.normals = new Float32Array(count * 3);
    this.position = new BufferAttribute(this.positions, 3).setUsage(DynamicDrawUsage);
    this.normal = new BufferAttribute(this.normals, 3).setUsage(DynamicDrawUsage);
    const uv = new Float32Array(count * 2);
    for (let i = 0; i <= segments; i++) {
      for (let j = 0; j <= radial; j++) {
        const k = (i * (radial + 1) + j) * 2;
        uv[k] = i / segments;
        uv[k + 1] = j / radial;
      }
    }
    const index: number[] = [];
    for (let i = 0; i < segments; i++) {
      for (let j = 0; j < radial; j++) {
        const a = i * (radial + 1) + j;
        const c = a + radial + 1;
        index.push(a, c, a + 1, c, c + 1, a + 1);
      }
    }
    geometry.setIndex(index);
    geometry.setAttribute("position", this.position);
    geometry.setAttribute("normal", this.normal);
    geometry.setAttribute("uv", new BufferAttribute(uv, 2));
    this.mesh = new Mesh(geometry, kit.plastic);
    this.mesh.frustumCulled = false;
  }

  route(poses: readonly Pose[]) {
    const { dense, lengths, samples, segments } = this;
    let count = 0;
    let total = 0;
    for (let s = 0; s + 1 < poses.length; s++) {
      const a = poses[s];
      const b = poses[s + 1];
      const chord = a.at.distanceTo(b.at);
      const angle = a.heading.angleTo(b.heading);
      // Bézier handles approximate a circular arc between the two tangents.
      const arm =
        angle < 1e-3 ? chord / 3 : (2 * chord * Math.tan(angle / 4)) / (3 * Math.sin(angle / 2));
      arm0.copy(a.at).addScaledVector(a.heading, arm);
      arm1.copy(b.at).addScaledVector(b.heading, -arm);
      for (let k = s === 0 ? 0 : 1; k <= fine; k++) {
        bezier(a.at, arm0, arm1, b.at, k / fine, dense[count]);
        if (count > 0) total += dense[count].distanceTo(dense[count - 1]);
        lengths[count] = total;
        count++;
      }
    }
    // Sample by arc length so pulses travel at constant speed.
    let j = 0;
    for (let i = 0; i <= segments; i++) {
      const want = (total * i) / segments;
      while (j < count - 2 && lengths[j + 1] < want) j++;
      const span = lengths[j + 1] - lengths[j];
      samples[i].lerpVectors(
        dense[j],
        dense[j + 1],
        span > 0 ? Math.min((want - lengths[j]) / span, 1) : 0,
      );
    }
    this.update();
  }

  // Applied the next time the cable is routed.
  swell(at: number, size: number) {
    this.swellAt = at;
    this.swellSize = size;
  }

  private update() {
    const { samples, segments, radial, radius, t, n, b, v } = this;
    for (const sample of samples) if (sample.y < radius) sample.y = radius;
    const { positions: position, normals: normal } = this;
    for (let i = 0; i <= segments; i++) {
      t.subVectors(samples[Math.min(i + 1, segments)], samples[Math.max(i - 1, 0)]).normalize();
      if (i === 0) {
        n.copy(Math.abs(t.y) < 0.9 ? up : forward)
          .cross(t)
          .normalize();
      } else {
        n.addScaledVector(t, -n.dot(t));
        if (n.lengthSq() < 1e-8) n.copy(Math.abs(t.y) < 0.9 ? up : forward).cross(t);
        n.normalize();
      }
      b.crossVectors(t, n);
      const width =
        radius * (1 + this.swellSize * Math.exp(-(((i / segments - this.swellAt) / 0.04) ** 2)));
      for (let j = 0; j <= radial; j++) {
        const angle = (j / radial) * Math.PI * 2;
        v.copy(n).multiplyScalar(Math.cos(angle)).addScaledVector(b, Math.sin(angle));
        const k = (i * (radial + 1) + j) * 3;
        normal[k] = v.x;
        normal[k + 1] = v.y;
        normal[k + 2] = v.z;
        position[k] = samples[i].x + v.x * width;
        position[k + 1] = samples[i].y + v.y * width;
        position[k + 2] = samples[i].z + v.z * width;
      }
    }
    this.position.needsUpdate = true;
    this.normal.needsUpdate = true;
  }
}

const confettiColours = [
  "#f43f5e",
  "#f59e0b",
  "#10b981",
  "#3b82f6",
  "#a855f7",
  "#ec4899",
  "#facc15",
  "#22d3ee",
];

type Piece = {
  age: number;
  life: number;
  flying: boolean;
  position: Vector3;
  velocity: Vector3;
  axis: Vector3;
  angle: number;
  spin: number;
  wobble: number;
  turn: Quaternion;
};

const flat = new Quaternion().setFromAxisAngle(new Vector3(1, 0, 0), -Math.PI / 2);
const upright = new Vector3(0, 1, 0);
const fade = 0.4;

export class Confetti {
  readonly mesh: InstancedMesh;
  readonly tops: Box3[] = [];
  private readonly pieces: Piece[] = [];
  private readonly matrix = new Matrix4();
  private readonly scale = new Vector3();
  private next = 0;

  constructor(kit: Kit, capacity = 120) {
    this.mesh = new InstancedMesh(
      kit.keep(new PlaneGeometry(0.0062, 0.0034)),
      kit.keep(new MeshStandardMaterial({ side: DoubleSide, roughness: 0.6 })),
      capacity,
    );
    this.mesh.frustumCulled = false;
    this.mesh.instanceMatrix.setUsage(DynamicDrawUsage);
    const colour = new Color();
    for (let i = 0; i < capacity; i++) {
      this.mesh.setColorAt(i, colour.set(confettiColours[i % confettiColours.length]));
      this.pieces.push({
        age: 0,
        life: 0,
        flying: false,
        position: new Vector3(),
        velocity: new Vector3(),
        axis: new Vector3(1, 0, 0),
        angle: 0,
        spin: 0,
        wobble: 0,
        turn: new Quaternion(),
      });
      this.mesh.setMatrixAt(i, this.matrix.makeScale(0, 0, 0));
    }
  }

  burst(origin: Vector3, count = 14) {
    for (let i = 0; i < count; i++) {
      const piece = this.pieces[this.next];
      this.next = (this.next + 1) % this.pieces.length;
      const theta = Math.random() * Math.PI * 2;
      const spread = 0.08 + Math.random() * 0.22;
      piece.age = 0;
      piece.life = 1.5 + Math.random() * 0.9;
      piece.flying = true;
      piece.position.copy(origin);
      piece.velocity.set(
        Math.cos(theta) * spread,
        0.55 + Math.random() * 0.35,
        Math.sin(theta) * spread,
      );
      piece.axis.set(Math.random() - 0.5, Math.random() - 0.5, Math.random() - 0.5).normalize();
      piece.angle = Math.random() * Math.PI;
      piece.spin = 5 + Math.random() * 6;
      piece.wobble = Math.random() * Math.PI * 2;
    }
  }

  update(delta: number) {
    const dt = Math.min(delta, 1 / 20);
    let moved = false;
    for (let i = 0; i < this.pieces.length; i++) {
      const piece = this.pieces[i];
      if (piece.age >= piece.life) continue;
      moved = true;
      piece.age += dt;
      if (piece.flying) {
        piece.velocity.y -= dt;
        piece.velocity.multiplyScalar(1 - 3.2 * dt);
        piece.wobble += dt * 5;
        piece.position.addScaledVector(piece.velocity, dt);
        piece.position.x += Math.sin(piece.wobble) * 0.01 * dt;
        piece.angle += piece.spin * dt;
        piece.turn.setFromAxisAngle(piece.axis, piece.angle);
        const { x, y, z } = piece.position;
        let floor = 0.0004;
        for (const top of this.tops)
          if (x > top.min.x && x < top.max.x && z > top.min.z && z < top.max.z)
            floor = Math.max(floor, top.max.y + 0.0004);
        if (y < floor && piece.velocity.y < 0) {
          piece.position.y = floor;
          piece.flying = false;
          piece.turn.setFromAxisAngle(upright, piece.angle).multiply(flat);
        }
      }
      this.scale.setScalar(Math.min(1, Math.max(0, (piece.life - piece.age) / fade)));
      this.matrix.compose(piece.position, piece.turn, this.scale);
      this.mesh.setMatrixAt(i, this.matrix);
    }
    if (moved) this.mesh.instanceMatrix.needsUpdate = true;
  }
}

export class Snooze {
  readonly group = new Group();
  private readonly letters: Sprite[] = [];

  constructor(kit: Kit) {
    const canvas = document.createElement("canvas");
    canvas.width = canvas.height = 64;
    const ctx = canvas.getContext("2d");
    if (ctx) {
      ctx.font = 'italic 700 52px "Geist Variable", ui-sans-serif, system-ui, sans-serif';
      ctx.textAlign = "center";
      ctx.textBaseline = "middle";
      ctx.fillStyle = "#ffffff";
      ctx.fillText("z", 32, 30);
    }
    const texture = kit.keep(new CanvasTexture(canvas));
    texture.colorSpace = SRGBColorSpace;
    for (let i = 0; i < 3; i++) {
      const letter = new Sprite(
        kit.keep(
          new SpriteMaterial({
            map: texture,
            color: "#8b8b94",
            transparent: true,
            depthWrite: false,
          }),
        ),
      );
      this.letters.push(letter);
      this.group.add(letter);
    }
  }

  update(time: number) {
    this.letters.forEach((letter, i) => {
      const phase = (time / 2.7 + i / 3) % 1;
      letter.position.set(phase * 0.03 + Math.sin(phase * 6 + i) * 0.004, phase * 0.075, 0);
      letter.scale.setScalar(0.012 + phase * 0.02);
      letter.material.opacity = Math.sin(phase * Math.PI) ** 0.8;
    });
  }
}

export class Pulse {
  readonly material: MeshPhysicalMaterial;
  private readonly texture: CanvasTexture;

  constructor(kit: Kit, colour: string) {
    const canvas = document.createElement("canvas");
    canvas.width = 256;
    canvas.height = 1;
    const ctx = canvas.getContext("2d");
    if (!ctx) throw new Error("2D canvas unavailable");
    const plastic = `#${kit.plastic.color.getHexString()}`;
    const band = ctx.createLinearGradient(0, 0, canvas.width, 0);
    band.addColorStop(0, plastic);
    band.addColorStop(0.36, plastic);
    band.addColorStop(0.5, colour);
    band.addColorStop(0.64, plastic);
    band.addColorStop(1, plastic);
    ctx.fillStyle = band;
    ctx.fillRect(0, 0, canvas.width, canvas.height);
    this.texture = kit.keep(new CanvasTexture(canvas));
    this.texture.colorSpace = SRGBColorSpace;
    this.texture.wrapS = RepeatWrapping;
    this.texture.repeat.x = 1.5;
    this.material = kit.keep(kit.plastic.clone());
    this.material.color.set("#ffffff");
    this.material.map = this.texture;
  }

  // A negative texture offset moves the bands towards the last plug.
  update(time: number) {
    this.texture.offset.x = -((time * 0.3 * this.texture.repeat.x) % 1);
  }
}

export function router(kit: Kit) {
  const group = new Group();
  const shell = kit.keep(new MeshStandardMaterial({ color: "#2f3238", roughness: 0.55 }));
  const body = new Mesh(kit.keep(slab(0.15, 0.1, 0.03, 0.012, 0.006)), shell);
  body.rotation.x = -Math.PI / 2;
  body.position.y = 0.015;
  group.add(body);
  for (const side of [-1, 1]) {
    const antenna = new Mesh(kit.keep(new CapsuleGeometry(0.0042, 0.09, 6, 12)), shell);
    antenna.position.set(side * 0.062, 0.075, -0.044);
    antenna.rotation.z = side * -0.16;
    group.add(antenna);
  }
  const lamp = kit.keep(new MeshBasicMaterial({ color: "#f59e0b", toneMapped: false }));
  const light = new Mesh(kit.keep(new SphereGeometry(0.0022, 12, 8)), lamp);
  light.position.set(-0.05, 0.016, 0.0502);
  group.add(light);
  return { group, lamp };
}

export function powerSupply(kit: Kit) {
  const group = new Group();
  const body = new Mesh(kit.keep(slab(0.066, 0.066, 0.029, 0.013, 0.006)), kit.plastic);
  body.rotation.x = -Math.PI / 2;
  body.position.y = 0.0145;
  group.add(body);
  const end = plug(kit);
  seat(end, new Vector3(-0.034, 0.0145, 0), new Vector3(1, 0, 0));
  const loose = plug(kit);
  const looseHeading = new Vector3(0.45, 0, 0.9).normalize();
  const tip = new Vector3(-0.1, 0.0036, 0.085);
  seat(loose, tip, looseHeading);
  const out = new Vector3(-1, 0, 0);
  const cable = new Cable(kit);
  cable.route([
    { at: new Vector3(-0.034 - plugTail, 0.0145, 0), heading: out },
    { at: new Vector3(-0.034 - plugTail - 0.03, 0.0016, 0.004), heading: out },
    { at: tip.clone().addScaledVector(looseHeading, -plugTail), heading: looseHeading },
  ]);
  group.add(end, loose, cable.mesh);
  return group;
}
