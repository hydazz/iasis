import { Link } from "@tanstack/react-router";

import plug from "@/assets/plug.svg";
import { cn } from "@/lib/utils";

export function Logo({ className }: { className?: string }) {
  return (
    <Link
      to="/"
      aria-label="Iasis home"
      className={cn(
        "inline-flex w-fit items-center gap-[0.22em] pb-[0.1em] text-[1.875rem] leading-none font-[670] tracking-[-0.087em]",
        className,
      )}
    >
      <span
        aria-hidden="true"
        className="size-[0.86em] bg-current mask-contain mask-center mask-no-repeat"
        style={{ maskImage: `url("${plug}")` }}
      />
      iasis
    </Link>
  );
}
