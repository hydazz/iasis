import { useRender } from "@base-ui/react/use-render";

import { buttonVariants } from "@/components/ui/button";
import { cn } from "@/lib/utils";

export function ShimmerButton({
  render,
  className,
  children,
  ...props
}: useRender.ComponentProps<"button">) {
  return useRender({
    defaultTagName: "button",
    render,
    props: {
      ...props,
      className: cn(
        buttonVariants({ size: "lg" }),
        "relative isolate overflow-hidden [--speed:3.5s]",
        className,
      ),
      children: (
        <>
          <span
            aria-hidden="true"
            className="pointer-events-none absolute inset-0 -z-20 [container-type:size] motion-reduce:hidden"
          >
            <span className="animate-shimmer-slide absolute inset-y-0 left-0 aspect-square h-full">
              <span className="animate-spin-around absolute -inset-full bg-[conic-gradient(from_225deg,transparent_0deg,var(--background)_80deg,transparent_95deg)] opacity-75" />
            </span>
          </span>
          <span
            aria-hidden="true"
            className="pointer-events-none absolute inset-[1.5px] -z-10 rounded-[inherit] bg-primary"
          />
          {children}
        </>
      ),
    },
  });
}
