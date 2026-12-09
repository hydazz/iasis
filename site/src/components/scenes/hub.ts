import { useGLTF } from "@react-three/drei";
import { useMemo } from "react";
import {
  Box3,
  CanvasTexture,
  Color,
  Group,
  Mesh,
  MeshStandardMaterial,
  SRGBColorSpace,
  type Texture,
  Vector3,
} from "three";

import clearModel from "@/assets/models/hardware.glb?url";
import caseModel from "@/assets/models/iasis.glb?url";

// Socket centres in metres, starting at port 1.
export const portX = [-0.05175, -0.02775, -0.00375, 0.02025, 0.04425];
const portY = 0.0028;
const faceZ = 0.0528;

// Linear RGB for the emission map.
export const light = {
  red: [1, 0.04, 0.08],
  amber: [1, 0.53, 0.025],
  green: [0.08, 1, 0.22],
  cyan: [0.025, 0.82, 1],
  blue: [0.04, 0.17, 1],
  purple: [0.77, 0.04, 1],
  white: [1, 1, 1],
} as const;

export type Light = readonly [number, number, number];

// Match the synchronised port pulse used by IasisOS.
export function pulsing(time: number) {
  const phase = (time % 1.2) / 1.2;
  return 0.25 + 1.5 * Math.min(phase, 1 - phase);
}

// LED positions on the front face in millimetres. The status light comes last.
const lightX = [-60.75, -36.75, -12.75, 11.25, 35.25, 60.25];
const lightZ = 2.5634;
// Distance in millimetres and brightness relative to the centre.
const glow = [
  [0, 1],
  [0.5, 0.93],
  [1, 0.74],
  [1.5, 0.53],
  [2, 0.36],
  [3, 0.17],
  [4, 0.09],
  [5, 0.047],
  [6, 0.021],
  [8, 0],
] as const;

export class HubLights {
  readonly texture: CanvasTexture;
  private readonly ctx: CanvasRenderingContext2D;
  private readonly colours = Array.from({ length: 6 }, () => new Color(0, 0, 0));
  private readonly srgb = new Color();
  private painted = "";

  constructor(source: Texture) {
    const canvas = document.createElement("canvas");
    canvas.width = 384;
    canvas.height = 56;
    const ctx = canvas.getContext("2d");
    if (!ctx) throw new Error("2D canvas unavailable");
    this.ctx = ctx;
    const texture = new CanvasTexture(canvas);
    texture.flipY = false;
    texture.colorSpace = SRGBColorSpace;
    texture.offset.copy(source.offset);
    texture.repeat.copy(source.repeat);
    texture.rotation = source.rotation;
    texture.center.copy(source.center);
    texture.channel = source.channel;
    texture.wrapS = source.wrapS;
    texture.wrapT = source.wrapT;
    this.texture = texture;
  }

  set(index: number, colour: Light, level = 1) {
    this.colours[index].setRGB(colour[0] * level, colour[1] * level, colour[2] * level);
  }

  paint() {
    const key = this.colours.map((colour) => colour.getHexString()).join();
    if (key === this.painted) return;
    this.painted = key;
    const { ctx } = this;
    const { width, height } = ctx.canvas;
    const scale = width / 136;
    ctx.globalCompositeOperation = "source-over";
    ctx.fillStyle = "#000000";
    ctx.fillRect(0, 0, width, height);
    ctx.globalCompositeOperation = "lighter";
    this.colours.forEach((colour, i) => {
      this.srgb.copy(colour).convertLinearToSRGB();
      const r = Math.round(Math.min(this.srgb.r, 1) * 255);
      const g = Math.round(Math.min(this.srgb.g, 1) * 255);
      const b = Math.round(Math.min(this.srgb.b, 1) * 255);
      if (r + g + b === 0) return;
      const x = ((lightX[i] + 68) / 136) * width;
      const y = ((14 - lightZ) / 20) * height;
      const radius = 8 * scale;
      const fill = ctx.createRadialGradient(x, y, 0, x, y, radius);
      for (const [distance, share] of glow)
        fill.addColorStop(distance / 8, `rgb(${r} ${g} ${b} / ${share})`);
      ctx.fillStyle = fill;
      ctx.fillRect(x - radius, y - radius, radius * 2, radius * 2);
    });
    this.texture.needsUpdate = true;
  }

  dispose() {
    this.texture.dispose();
  }
}

export type Hub = {
  // Sits on y = 0, centred on x and z, front towards +Z.
  group: Group;
  lights: HubLights | null;
  port(index: number, target: Vector3): Vector3;
  upstream(target: Vector3): Vector3;
  dispose(): void;
};

export function useHub(model: "case" | "clear", { physical = false } = {}): Hub {
  const { scene } = useGLTF(model === "case" ? caseModel : clearModel, false, false);
  return useMemo(() => {
    const root = scene.clone(true);
    const meshes: Mesh[] = [];
    root.traverse((object) => {
      if (object instanceof Mesh) meshes.push(object);
    });
    const owned: { dispose(): void }[] = [];
    let lights: HubLights | null = null;
    for (const mesh of meshes) {
      const { material } = mesh;
      if (!(material instanceof MeshStandardMaterial) || material.name !== "Frosted white polymer")
        continue;
      if (model === "clear") {
        const clear = material.clone();
        clear.depthWrite = false;
        mesh.material = clear;
        mesh.renderOrder = 1;
        owned.push(clear);
        continue;
      }
      if (!material.emissiveMap) continue;
      lights = new HubLights(material.emissiveMap);
      // Transmission needs an extra render pass in the close-up.
      const shell = physical
        ? material.clone()
        : new MeshStandardMaterial({
            name: material.name,
            color: material.color,
            roughness: 0.5,
            emissive: material.emissive,
            emissiveIntensity: material.emissiveIntensity,
          });
      shell.emissiveIntensity = material.emissiveIntensity * 2.2;
      shell.emissiveMap = lights.texture;
      mesh.material = shell;
      owned.push(shell, lights);
    }
    const lift = -new Box3().setFromObject(root).min.y;
    root.position.y = lift;
    const group = new Group();
    group.add(root);
    return {
      group,
      lights,
      port: (index, target) => target.set(portX[index], portY + lift, faceZ),
      upstream: (target) => target.set(0.05, portY + lift, -faceZ),
      dispose: () => {
        for (const item of owned) item.dispose();
      },
    };
  }, [scene, model, physical]);
}
