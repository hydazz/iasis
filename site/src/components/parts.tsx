import { Plus } from "lucide-react";

import board from "@/assets/parts/board.webp";
import enclosure from "@/assets/parts/case.webp";
import display from "@/assets/parts/display.webp";

const parts = [
  { src: board, label: "Board" },
  { src: enclosure, label: "Case" },
  { src: display, label: "Screen" },
];

export function Parts() {
  return (
    <ul className="grid gap-px border-t bg-border md:grid-cols-3">
      {parts.map(({ src, label }, index) => (
        <li key={label} className="relative bg-background">
          {index > 0 && (
            <span
              aria-hidden="true"
              className="absolute top-0 left-1/2 z-10 flex size-7 -translate-1/2 items-center justify-center rounded-full border bg-background text-muted-foreground md:top-1/2 md:left-0"
            >
              <Plus className="size-3.5" />
            </span>
          )}
          <figure className="flex flex-col gap-4 p-(--site-pad) pt-10 md:pt-(--site-pad)">
            <img
              src={src}
              alt=""
              width={1200}
              height={750}
              loading="lazy"
              decoding="async"
              className="h-auto w-full"
            />
            <figcaption className="text-sm text-muted-foreground">{label}</figcaption>
          </figure>
        </li>
      ))}
    </ul>
  );
}
