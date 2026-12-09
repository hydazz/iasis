import type { ReactNode } from "react";

import { GridPattern } from "@/components/ui/grid-pattern";

export function PageHero({
  title,
  children,
  visual,
}: {
  title: ReactNode;
  children?: ReactNode;
  visual: ReactNode;
}) {
  return (
    <section aria-labelledby="page-title" className="site-container grid md:grid-cols-2">
      <div className="site-cell flex flex-col justify-center gap-6">
        <h1 id="page-title">{title}</h1>
        {children}
      </div>
      <div className="relative isolate flex min-h-72 min-w-0 items-center md:min-h-[clamp(26rem,40vw,36rem)]">
        <GridPattern
          width={32}
          height={32}
          className="-z-10 fill-transparent stroke-border [mask-image:radial-gradient(ellipse_at_center,#000_15%,transparent_72%)]"
        />
        {visual}
      </div>
    </section>
  );
}
