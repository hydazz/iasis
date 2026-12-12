import { ContactShadows } from "@react-three/drei";
import { Canvas, useFrame, useThree } from "@react-three/fiber";
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  type ReactNode,
  type RefObject,
} from "react";
import {
  Box3,
  Color,
  NeutralToneMapping,
  type Object3D,
  PerspectiveCamera,
  PMREMGenerator,
  Quaternion,
  ShaderMaterial,
  Vector2,
  Vector3,
} from "three";
import { RoomEnvironment } from "three/examples/jsm/environments/RoomEnvironment.js";

import { Follow, followRange, Spin } from "@/lib/follow";

export type SceneProps = {
  active: boolean;
  // Stays true after half the stage has entered the viewport.
  seen: boolean;
  still: boolean;
  state?: string;
  element: RefObject<HTMLDivElement | null>;
};

export type Direction = readonly [number, number, number];

function Lighting() {
  const get = useThree((state) => state.get);
  useLayoutEffect(() => {
    const { gl, scene } = get();
    const generator = new PMREMGenerator(gl);
    const room = new RoomEnvironment();
    const environment = generator.fromScene(room, 0.04).texture;
    room.dispose();
    generator.dispose();
    scene.environment = environment;
    scene.environmentIntensity = 0.45;
    gl.toneMappingExposure = 0.97;
    return () => {
      scene.environment = null;
      environment.dispose();
    };
  }, [get]);
  return (
    <>
      <directionalLight position={[-0.25, 1.5, -0.45]} intensity={0.75} />
      <pointLight position={[0, 0.21, -0.12]} intensity={0.32} />
    </>
  );
}

export function corners(...objects: Object3D[]) {
  const points: Vector3[] = [];
  const box = new Box3();
  for (const object of objects) {
    object.updateWorldMatrix(true, true);
    box.setFromObject(object);
    for (let i = 0; i < 8; i++) {
      points.push(
        new Vector3(
          i & 1 ? box.max.x : box.min.x,
          i & 2 ? box.max.y : box.min.y,
          i & 4 ? box.max.z : box.min.z,
        ),
      );
    }
  }
  return points;
}

const forward = new Vector3();
const right = new Vector3();
const upward = new Vector3();
const centre = new Vector3();
const offset = new Vector3();
const turning = new Quaternion();
const pitched = new Quaternion();
const turned = [new Vector3(), new Vector3(), new Vector3()];
const up = new Vector3(0, 1, 0);

function reach(
  points: readonly Vector3[],
  ahead: Vector3,
  across: Vector3,
  above: Vector3,
  tan: number,
  aspect: number,
) {
  let distance = 0;
  for (const point of points) {
    offset.subVectors(point, centre);
    const along = offset.dot(ahead);
    distance = Math.max(
      distance,
      Math.abs(offset.dot(above)) / tan - along,
      Math.abs(offset.dot(across)) / (tan * aspect) - along,
    );
  }
  return distance;
}

function orbit(yaw: number, pitch: number, axis: Vector3) {
  return turning.setFromAxisAngle(up, -yaw).multiply(pitched.setFromAxisAngle(axis, pitch));
}

export type Turn = "follow" | "spin" | "still";

const turns = Array.from({ length: 24 }, (_, i) => (i / 24) * Math.PI * 2);

type View = { centre: Vector3; eye: Vector3; right: Vector3 };

function fit(
  points: readonly Vector3[],
  from: Direction,
  fill: number,
  turn: Turn,
  camera: PerspectiveCamera,
  aspect: number,
  view: View,
) {
  const tan = Math.tan((camera.fov * Math.PI) / 360) * fill;
  forward
    .set(...from)
    .normalize()
    .negate();
  right.crossVectors(forward, camera.up).normalize();
  upward.crossVectors(right, forward);
  centre.set(0, 0, 0);
  for (const point of points) centre.add(point);
  centre.divideScalar(points.length);
  let distance = 0;
  // A spinning model needs a fixed pivot. Other views can centre the projected bounds.
  for (let round = 0; round < (turn === "spin" ? 0 : 3); round++) {
    distance = reach(points, forward, right, upward, tan, aspect);
    let left = Infinity;
    let rightmost = -Infinity;
    let bottom = Infinity;
    let top = -Infinity;
    for (const point of points) {
      offset.subVectors(point, centre);
      const depth = offset.dot(forward) + distance;
      const x = offset.dot(right) / depth;
      const y = offset.dot(upward) / depth;
      left = Math.min(left, x);
      rightmost = Math.max(rightmost, x);
      bottom = Math.min(bottom, y);
      top = Math.max(top, y);
    }
    centre
      .addScaledVector(right, ((left + rightmost) / 2) * distance)
      .addScaledVector(upward, ((bottom + top) / 2) * distance);
  }
  const yaws = { follow: [-followRange.yaw, followRange.yaw], spin: turns, still: [0] }[turn];
  const pitches = turn === "follow" ? [-followRange.pitch, followRange.pitch] : [0];
  for (const yaw of yaws) {
    for (const pitch of pitches) {
      const rotation = orbit(yaw, pitch, right);
      const [ahead, across, above] = turned;
      ahead.copy(forward).applyQuaternion(rotation);
      across.copy(right).applyQuaternion(rotation);
      above.copy(upward).applyQuaternion(rotation);
      distance = Math.max(distance, reach(points, ahead, across, above, tan, aspect));
    }
  }
  view.centre.copy(centre);
  view.eye.copy(centre).addScaledVector(forward, -distance);
  view.right.copy(right);
  return distance;
}

// Fit the full range of rotation inside the viewport.
export function useCamera(
  element: RefObject<HTMLDivElement | null>,
  points: readonly Vector3[],
  from: Direction,
  fill = 0.9,
  turn: Turn = "follow",
) {
  const get = useThree((state) => state.get);
  const width = useThree((state) => state.size.width);
  const height = useThree((state) => state.size.height);
  const framing = useRef<View>({ centre: new Vector3(), eye: new Vector3(), right: new Vector3() });
  const turner = useRef<Follow | Spin | null>(null);

  useLayoutEffect(() => {
    const { camera, invalidate } = get();
    if (!(camera instanceof PerspectiveCamera) || points.length === 0) return;
    const aspect = width / Math.max(height, 1);
    const distance = fit(points, from, fill, turn, camera, aspect, framing.current);
    camera.near = distance / 20;
    camera.far = distance * 8;
    camera.updateProjectionMatrix();
    invalidate();
  }, [get, width, height, points, from, fill, turn]);

  useEffect(() => {
    const node = element.current;
    if (!node || turn === "still") return undefined;
    const { invalidate } = get();
    const instance = turn === "spin" ? new Spin(node, invalidate) : new Follow(node, invalidate);
    turner.current = instance;
    return () => {
      instance.dispose();
      turner.current = null;
    };
  }, [element, get, turn]);

  useFrame(({ camera, invalidate }, delta) => {
    const view = framing.current;
    const instance = turner.current;
    if (instance?.step(delta)) invalidate();
    const rotation = orbit(instance?.yaw ?? 0, instance?.pitch ?? 0, view.right);
    camera.position.copy(view.eye).sub(view.centre).applyQuaternion(rotation).add(view.centre);
    camera.lookAt(view.centre);
  });
}

// Reduced motion uses the time supplied by the scene.
export function useTimeline(
  { still, seen }: Pick<SceneProps, "still" | "seen">,
  length: number,
  rest: number,
) {
  const get = useThree((state) => state.get);
  const elapsed = useRef(0);
  return useCallback(
    (delta: number) => {
      if (still) return rest;
      if (!seen) return 0;
      // The first frame back includes time spent off screen.
      elapsed.current = Math.min(elapsed.current + Math.min(delta, 0.1), length);
      const state = get();
      if (elapsed.current >= length && state.frameloop !== "demand") state.setFrameloop("demand");
      return elapsed.current;
    },
    [get, still, seen, length, rest],
  );
}

// A grid on the table plane, in the page's border colour. It fades out before the canvas edges,
// like the flat grid behind 2D pictures, and draws under the contact shadow.
const floorShader = {
  vertexShader: /* glsl */ `
    varying vec3 world;
    void main() {
      vec4 position4 = modelMatrix * vec4(position, 1.0);
      world = position4.xyz;
      gl_Position = projectionMatrix * viewMatrix * position4;
    }
  `,
  fragmentShader: /* glsl */ `
    uniform vec3 colour;
    uniform float cell;
    uniform vec2 viewport;
    varying vec3 world;
    void main() {
      vec2 at = world.xz / cell;
      vec2 width = fwidth(at);
      vec2 grid = abs(fract(at - 0.5) - 0.5) / width;
      float line = 1.0 - min(min(grid.x, grid.y), 1.0);
      // Drop lines once cells shrink to a few pixels, before they shimmer.
      line *= 1.0 - smoothstep(0.15, 0.4, max(width.x, width.y));
      vec2 edge = gl_FragCoord.xy / viewport * 2.0 - 1.0;
      float fade = 1.0 - smoothstep(0.2, 1.0, length(edge));
      gl_FragColor = vec4(colour, line * fade);
      #include <colorspace_fragment>
    }
  `,
};

const scheme = "(prefers-color-scheme: dark)";

function Floor({ cell }: { cell: number }) {
  const invalidate = useThree((state) => state.invalidate);
  const material = useMemo(
    () =>
      new ShaderMaterial({
        ...floorShader,
        uniforms: {
          colour: { value: new Color() },
          cell: { value: cell },
          viewport: { value: new Vector2(1, 1) },
        },
        transparent: true,
        depthWrite: false,
      }),
    [cell],
  );
  useEffect(() => {
    const query = matchMedia(scheme);
    const paint = () => {
      material.uniforms.colour.value.set(getComputedStyle(document.body).borderTopColor);
      invalidate();
    };
    paint();
    query.addEventListener("change", paint);
    return () => {
      query.removeEventListener("change", paint);
      material.dispose();
    };
  }, [material, invalidate]);
  useFrame(({ gl }) => gl.getDrawingBufferSize(material.uniforms.viewport.value));
  return (
    <mesh rotation-x={-Math.PI / 2} position-y={-0.001} renderOrder={-1} material={material}>
      <planeGeometry args={[10, 10]} />
    </mesh>
  );
}

// Mount inside the canvas's Suspense boundary so the fade waits for the model.
function FadeIn() {
  const canvas = useThree((state) => state.gl.domElement);
  useLayoutEffect(() => {
    if (matchMedia("(prefers-reduced-motion: reduce)").matches) return undefined;
    const fade = canvas.animate({ opacity: [0, 1] }, { duration: 300, easing: "ease-out" });
    return () => fade.cancel();
  }, [canvas]);
  return null;
}

export function SceneCanvas({
  running = false,
  shadow = { scale: 1.2, far: 0.5, opacity: 0.42 },
  floor = 0.025,
  children,
}: {
  running?: boolean;
  shadow?: { scale: number; far: number; opacity: number; blur?: number } | null;
  // Floor grid cell size in metres.
  floor?: number | null;
  children: ReactNode;
}) {
  return (
    <Canvas
      frameloop={running ? "always" : "demand"}
      dpr={[1, 1.75]}
      gl={{ antialias: true, alpha: true, toneMapping: NeutralToneMapping }}
      camera={{ fov: 26, near: 0.01, far: 20 }}
    >
      <Lighting />
      {floor && <Floor cell={floor} />}
      {children}
      <FadeIn />
      {shadow && (
        <ContactShadows
          position={[0, -0.0005, 0]}
          scale={shadow.scale}
          far={shadow.far}
          opacity={shadow.opacity}
          blur={shadow.blur ?? 2.6}
          resolution={512}
        />
      )}
    </Canvas>
  );
}
