import {
  Component,
  lazy,
  startTransition,
  Suspense,
  useCallback,
  useEffect,
  useRef,
  useState,
  useSyncExternalStore,
  type ReactNode,
  type RefObject,
} from "react";
import { preload } from "react-dom";

import { cn } from "@/lib/utils";

import type { SceneName } from "./scenes";
import { hubModels } from "./scenes/models";

const Scene = import.meta.env.SSR ? null : lazy(() => import("./scenes"));

class Boundary extends Component<
  { children: ReactNode; onError: () => void },
  { failed: boolean }
> {
  state = { failed: false };

  static getDerivedStateFromError() {
    return { failed: true };
  }

  componentDidCatch() {
    this.props.onError();
  }

  render() {
    return this.state.failed ? null : this.props.children;
  }
}

let webglSupport: boolean | undefined;

function supportsWebGL() {
  if (webglSupport === undefined) {
    const context = document.createElement("canvas").getContext("webgl2");
    webglSupport = context !== null;
    context?.getExtension("WEBGL_lose_context")?.loseContext();
  }
  return webglSupport;
}

const reducedMotion = "(prefers-reduced-motion: reduce)";

function watchMotion(change: () => void) {
  const query = matchMedia(reducedMotion);
  query.addEventListener("change", change);
  return () => query.removeEventListener("change", change);
}

const prefersStill = () => matchMedia(reducedMotion).matches;
const unchanging = () => () => {};

export function Stage({
  scene,
  state,
  cue,
  label,
  className,
}: {
  scene: SceneName;
  // Page state the scene follows, such as the lit pin group.
  state?: string;
  // The timeline also waits for this element to be fully in view.
  cue?: RefObject<HTMLElement | null>;
  label?: string;
  className?: string;
}) {
  const element = useRef<HTMLDivElement>(null);
  const [near, setNear] = useState(false);
  const [active, setActive] = useState(false);
  const [seen, setSeen] = useState(false);
  const [crashed, setCrashed] = useState(false);
  const webgl = useSyncExternalStore(unchanging, supportsWebGL, () => true);
  const still = useSyncExternalStore(watchMotion, prefersStill, () => false);
  const spin = scene === "clear";
  const failed = !webgl || crashed;
  const onError = useCallback(() => setCrashed(true), []);

  if (scene === "case" || scene === "clear") {
    preload(hubModels[scene], {
      as: "fetch",
      crossOrigin: "anonymous",
      fetchPriority: "low",
    });
  }

  useEffect(() => {
    const node = element.current;
    if (!node || !webgl) return undefined;
    const approach = new IntersectionObserver(
      ([entry]) => {
        if (!entry.isIntersecting) return;
        // Keep the existing stage until the scene is ready to draw.
        startTransition(() => setNear(true));
        approach.disconnect();
      },
      { rootMargin: "160px 0px" },
    );
    let half = false;
    let cued = !cue?.current;
    const visible = new IntersectionObserver(
      ([entry]) => {
        setActive(entry.isIntersecting);
        half = entry.intersectionRatio >= 0.5;
        if (half && cued) setSeen(true);
      },
      { threshold: [0, 0.5] },
    );
    const header = document.getElementById("site-header")?.offsetHeight ?? 0;
    const cueing = new IntersectionObserver(
      ([entry]) => {
        cued = entry.intersectionRatio >= 1;
        if (half && cued) setSeen(true);
      },
      { threshold: 1, rootMargin: `-${header}px 0px 0px 0px` },
    );
    approach.observe(node);
    visible.observe(node);
    if (cue?.current) cueing.observe(cue.current);
    return () => {
      approach.disconnect();
      visible.disconnect();
      cueing.disconnect();
    };
  }, [webgl, cue]);

  return (
    <div
      ref={element}
      role={label ? "img" : undefined}
      aria-hidden={label ? undefined : true}
      aria-label={label}
      aria-description={spin ? "Use the left and right arrow keys to rotate." : undefined}
      tabIndex={spin ? 0 : undefined}
      className={cn(
        "relative min-w-0",
        spin &&
          "cursor-grab touch-pan-y outline-none select-none focus-visible:ring-[3px] focus-visible:ring-ring/50 focus-visible:ring-inset active:cursor-grabbing",
        failed && "hidden",
        className,
      )}
    >
      <Suspense fallback={null}>
        {Scene && near && !failed && (
          <div className="absolute inset-0">
            <Boundary onError={onError}>
              <Scene
                name={scene}
                state={state}
                active={active}
                seen={seen}
                still={still}
                element={element}
              />
            </Boundary>
          </div>
        )}
      </Suspense>
    </div>
  );
}
