import { useEffect, useRef, type ReactNode } from "react";

import { Follow } from "@/lib/follow";
import { cn } from "@/lib/utils";

export function Tilt({ className, children }: { className?: string; children: ReactNode }) {
  const area = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const node = area.current;
    if (!node) return undefined;
    let frame = 0;
    let last = 0;
    const tick = (now: number) => {
      const moving = follow.step((now - last) / 1000);
      last = now;
      node.style.setProperty("--yaw", `${follow.yaw}rad`);
      node.style.setProperty("--pitch", `${-follow.pitch}rad`);
      frame = moving ? requestAnimationFrame(tick) : 0;
    };
    const follow = new Follow(node, () => {
      if (frame) return;
      last = performance.now();
      frame = requestAnimationFrame(tick);
    });
    return () => {
      cancelAnimationFrame(frame);
      follow.dispose();
    };
  }, []);

  return (
    <div
      ref={area}
      className={cn(
        "perspective-[1400px] *:[transform:rotateX(var(--pitch,0rad))_rotateY(var(--yaw,0rad))]",
        className,
      )}
    >
      {children}
    </div>
  );
}
