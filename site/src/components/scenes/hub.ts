import { useGLTF } from "@react-three/drei";
import { useEffect, useMemo } from "react";
import { Box3, FrontSide, Group, Mesh, MeshStandardMaterial, Vector3 } from "three";

import { hubModels } from "./models";

// Socket centres in metres, starting at port 1.
export const portX = [-0.05175, -0.02775, -0.00375, 0.02025, 0.04425];
const portY = 0.0028;
const faceZ = 0.0528;

// Match the synchronised port pulse used by IasisOS.
export function pulsing(time: number) {
  const phase = (time % 1.2) / 1.2;
  return 0.25 + 1.5 * Math.min(phase, 1 - phase);
}

export type Hub = {
  // Sits on y = 0, centred on x and z, front towards +Z.
  group: Group;
  shell: MeshStandardMaterial;
  port(index: number, target: Vector3): Vector3;
  upstream(target: Vector3): Vector3;
};

export function useHub(model: keyof typeof hubModels): Hub {
  const { scene } = useGLTF(hubModels[model], false);
  const hub = useMemo<Hub>(() => {
    const root = scene.clone(true);
    // The GLTF cache shares the light map. Each scene controls its own material.
    let shell: MeshStandardMaterial | undefined;
    root.traverse((mesh) => {
      if (!(mesh instanceof Mesh)) return;
      const { material } = mesh;
      if (!(material instanceof MeshStandardMaterial) || !material.emissiveMap) return;
      shell = material.clone();
      if (model === "clear") {
        // The inside of the lid sits flush against the display glass.
        shell.side = FrontSide;
        shell.depthWrite = false;
        mesh.renderOrder = 1;
      }
      mesh.material = shell;
    });
    if (!shell) throw new Error("Hub model has no panel light map");
    const lift = -new Box3().setFromObject(root).min.y;
    root.position.y = lift;
    const group = new Group();
    group.add(root);
    return {
      group,
      shell,
      port: (index, target) => target.set(portX[index], portY + lift, faceZ),
      upstream: (target) => target.set(0.05, portY + lift, -faceZ),
    };
  }, [scene, model]);
  useEffect(() => () => hub.shell.dispose(), [hub]);
  return hub;
}
