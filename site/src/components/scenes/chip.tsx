import { useGLTF } from "@react-three/drei";
import { useFrame, useThree } from "@react-three/fiber";
import { useEffect, useMemo, useRef } from "react";
import {
  BufferGeometry,
  Color,
  Float32BufferAttribute,
  Group,
  Mesh,
  MeshBasicMaterial,
  Vector3,
} from "three";

import rp2354Model from "@/assets/models/rp2354.glb?url";
import rp2354 from "@/assets/models/rp2354.json";
import usb7206cModel from "@/assets/models/usb7206c.glb?url";
import usb7206c from "@/assets/models/usb7206c.json";

import { type Direction, SceneCanvas, type SceneProps, useCamera } from "./canvas";

// scripts/chips.py exports millimetres from the chip centre, with y towards the front.
// Each row's bitmask indexes the names in groups.
type Copper = {
  ref: string;
  angle: number;
  parts: number;
  groups: string[];
  // x, y, width, height, angle, rounding, groups, soldered
  pads: number[][];
  // x1, y1, x2, y2, width, groups
  tracks: number[][];
  // x, y, size, drill, groups
  vias: number[][];
};

export type ChipName = "rp2354" | "usb7206c";

const chips: Record<ChipName, { model: string; copper: Copper }> = {
  rp2354: { model: rp2354Model, copper: rp2354 },
  usb7206c: { model: usb7206cModel, copper: usb7206c },
};

// Layer heights in millimetres. Pads sit above traces.
const trackLevel = 0.012;
const padLevel = 0.03;

const copperColour = new Color("#b87333");

const from: Direction = [0, 0.92, 0.42];

class Shapes {
  private readonly positions: number[] = [];

  get empty() {
    return this.positions.length === 0;
  }

  private vertex(x: number, y: number, level: number) {
    this.positions.push(x * 0.001, level * 0.001, y * 0.001);
  }

  add(outline: readonly (readonly [number, number])[], level: number) {
    const [cx, cy] = outline.reduce(([sx, sy], [x, y]) => [sx + x, sy + y], [0, 0]);
    const centre = [cx / outline.length, cy / outline.length] as const;
    for (let i = 0; i < outline.length; i++) {
      // Wind clockwise in board coordinates so the triangles face up.
      for (const [x, y] of [centre, outline[(i + 1) % outline.length], outline[i]])
        this.vertex(x, y, level);
    }
  }

  ring(x: number, y: number, size: number, drill: number, level: number) {
    const outer = disc(x, y, size);
    const inner = disc(x, y, drill);
    for (let i = 0; i < outer.length; i++) {
      const next = (i + 1) % outer.length;
      for (const [px, py] of [inner[i], outer[next], outer[i], inner[i], inner[next], outer[next]])
        this.vertex(px, py, level);
    }
  }

  build() {
    const geometry = new BufferGeometry();
    geometry.setAttribute("position", new Float32BufferAttribute(this.positions, 3));
    return geometry;
  }
}

function arc(x: number, y: number, r: number, start: number, end: number, steps: number) {
  return Array.from({ length: steps + 1 }, (_, i) => {
    const a = start + ((end - start) * i) / steps;
    return [x + r * Math.cos(a), y + r * Math.sin(a)] as const;
  });
}

function track([x1, y1, x2, y2, width]: number[]) {
  const r = width / 2;
  const a = Math.atan2(y2 - y1, x2 - x1);
  return [
    ...arc(x2, y2, r, a - Math.PI / 2, a + Math.PI / 2, 4),
    ...arc(x1, y1, r, a + Math.PI / 2, a + (3 * Math.PI) / 2, 4),
  ];
}

// KiCad measures pad angles counterclockwise with y pointing down the board.
function pad([x, y, width, height, angle, rounding]: number[]) {
  const r = Math.max(rounding * Math.min(width, height), 0.001);
  const w = width / 2 - r;
  const h = height / 2 - r;
  const corners = [
    ...arc(w, h, r, 0, Math.PI / 2, 3),
    ...arc(-w, h, r, Math.PI / 2, Math.PI, 3),
    ...arc(-w, -h, r, Math.PI, (3 * Math.PI) / 2, 3),
    ...arc(w, -h, r, (3 * Math.PI) / 2, 2 * Math.PI, 3),
  ];
  const turn = (angle * Math.PI) / 180;
  const cos = Math.cos(turn);
  const sin = Math.sin(turn);
  return corners.map(([dx, dy]) => [x + dx * cos + dy * sin, y - dx * sin + dy * cos] as const);
}

function disc(x: number, y: number, diameter: number, steps = 14) {
  return arc(x, y, diameter / 2, 0, 2 * Math.PI, steps).slice(0, -1);
}

function palette() {
  const dark = matchMedia("(prefers-color-scheme: dark)").matches;
  const page = new Color(getComputedStyle(document.body).backgroundColor);
  return {
    trace: page.lerp(copperColour, dark ? 0.2 : 0.24),
    lit: new Color(dark ? "#ffad6b" : "#b0531a"),
    solder: new Color(dark ? "#c4c8cd" : "#9fa4aa"),
    gold: new Color(dark ? "#d9a54a" : "#c18a2c"),
  };
}

type Board = {
  group: Group;
  sets: {
    groups: number;
    trace: MeshBasicMaterial;
    solder: MeshBasicMaterial;
    gold: MeshBasicMaterial;
  }[];
  dispose(): void;
};

function useBoard(name: ChipName): Board {
  const { model, copper } = chips[name];
  const { scene } = useGLTF(model, false, false);
  return useMemo(() => {
    const owned: { dispose(): void }[] = [];
    const parts = scene.clone(true);
    parts.position.y = -(parts.getObjectByName(copper.ref)?.position.y ?? 0);
    const board = new Group();
    board.add(parts);
    // Orient pin 1 at the top left.
    board.rotation.y = (-copper.angle * Math.PI) / 180;

    const add = (shapes: Shapes) => {
      const material = new MeshBasicMaterial({ toneMapped: false });
      owned.push(material);
      if (shapes.empty) return material;
      const geometry = shapes.build();
      board.add(new Mesh(geometry, material));
      owned.push(geometry);
      return material;
    };

    const sets: Board["sets"] = [];
    const found = new Set([
      ...copper.tracks.map((row) => row[5]),
      ...copper.vias.map((row) => row[4]),
      ...copper.pads.map((row) => row[6]),
    ]);
    for (const groups of found) {
      const traces = new Shapes();
      for (const row of copper.tracks) if (row[5] === groups) traces.add(track(row), trackLevel);
      for (const [x, y, size, drill, set] of copper.vias)
        if (set === groups) traces.ring(x, y, size, drill, trackLevel);
      const soldered = new Shapes();
      const bare = new Shapes();
      for (const row of copper.pads)
        if (row[6] === groups) (row[7] ? soldered : bare).add(pad(row), padLevel);
      sets.push({ groups, trace: add(traces), solder: add(soldered), gold: add(bare) });
    }

    return {
      group: board,
      sets,
      dispose: () => {
        for (const item of owned) item.dispose();
      },
    };
  }, [scene, copper]);
}

function Chip({ name, state, still, element, onReady }: SceneProps & { name: ChipName }) {
  const board = useBoard(name);
  const invalidate = useThree((three) => three.invalidate);
  const { copper } = chips[name];
  const lit = copper.groups.indexOf(state ?? "");
  const aim = useRef(lit);
  const colours = useRef<ReturnType<typeof palette> | null>(null);
  const settled = useRef(false);
  const levels = useRef(new Map<number, number>());
  // Fit the parts. The surrounding copper extends beyond the view.
  const frame = useMemo(() => {
    const r = copper.parts * 0.001;
    const points: Vector3[] = [];
    for (let i = 0; i < 16; i++) {
      const a = (i / 16) * Math.PI * 2;
      points.push(new Vector3(r * Math.cos(a), 0, r * Math.sin(a)));
    }
    points.push(new Vector3(0, 0.001, 0));
    return points;
  }, [copper]);
  useCamera(element, frame, from, 0.62, "still");

  useEffect(() => () => board.dispose(), [board]);
  useEffect(() => onReady(), [onReady]);
  useEffect(() => {
    aim.current = lit;
    settled.current = false;
    invalidate();
  }, [lit, invalidate]);
  useEffect(() => {
    const scheme = matchMedia("(prefers-color-scheme: dark)");
    const repaint = () => {
      colours.current = palette();
      settled.current = false;
      invalidate();
    };
    repaint();
    scheme.addEventListener("change", repaint);
    return () => scheme.removeEventListener("change", repaint);
  }, [invalidate]);

  useFrame((_, delta) => {
    const paint = colours.current;
    if (settled.current || !paint) return;
    const ease = still ? 1 : 1 - Math.exp(-10 * Math.min(delta, 0.1));
    let moving = false;
    for (const set of board.sets) {
      const target = aim.current >= 0 && set.groups & (1 << aim.current) ? 1 : 0;
      const was = levels.current.get(set.groups) ?? target;
      let level = was + (target - was) * ease;
      if (Math.abs(target - level) < 0.002) level = target;
      else moving = true;
      levels.current.set(set.groups, level);
      set.trace.color.copy(paint.trace).lerp(paint.lit, level);
      set.solder.color.copy(paint.solder).lerp(paint.lit, level);
      set.gold.color.copy(paint.gold).lerp(paint.lit, level);
    }
    settled.current = !moving;
    if (moving) invalidate();
  });

  return <primitive object={board.group} />;
}

export function ChipScene(props: SceneProps & { name: ChipName }) {
  return (
    <SceneCanvas shadow={null} floor={null}>
      <Chip {...props} />
    </SceneCanvas>
  );
}
