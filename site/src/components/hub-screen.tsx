import screen from "@/assets/screen-port.svg";

// Callout targets in screen pixels (128 × 64), from the frame that `mise run firmware:screen`
// draws with port 1 selected.
const port = { x: 2.5, y: 18.5 };
const voltage = { x: 10.5, y: 51.5 };

const leader = "pointer-events-none absolute left-[calc(var(--bezel)/-2)] border-muted-foreground";
const label = "ml-[calc(var(--bezel)/2)] text-sm text-muted-foreground";
// The gap between a label and its leader.
const clear = "0.375rem";

function Dot({ x, y }: { x: number; y: number }) {
  return (
    <span
      className="absolute size-1.5 -translate-1/2 rounded-full bg-muted-foreground"
      style={{ left: `${(x / 128) * 100}%`, top: `${(y / 64) * 100}%` }}
    />
  );
}

export function HubScreen() {
  return (
    <figure className="flex w-full max-w-xl flex-col gap-(--gap) [--bezel:0.625rem] [--gap:1.5rem] md:[--bezel:0.875rem]">
      <span aria-hidden="true" className={label}>
        Selected port
      </span>
      <div className="rounded-xl bg-black p-(--bezel) shadow-md">
        <div className="relative">
          <img
            src={screen}
            width={128}
            height={64}
            alt="The screen with port 1 selected. The port's box is highlighted and its voltage shows below."
            className="block h-auto w-full"
          />
          <span
            aria-hidden="true"
            className={`${leader} border-b-[1.5px] border-l-[1.5px]`}
            style={{
              top: `calc(${clear} - var(--bezel) - var(--gap))`,
              width: `calc(var(--bezel) / 2 + ${(port.x / 128) * 100}%)`,
              height: `calc(var(--bezel) + var(--gap) - ${clear} + ${(port.y / 64) * 100}%)`,
            }}
          />
          <span
            aria-hidden="true"
            className={`${leader} border-t-[1.5px] border-l-[1.5px]`}
            style={{
              bottom: `calc(${clear} - var(--bezel) - var(--gap))`,
              width: `calc(var(--bezel) / 2 + ${(voltage.x / 128) * 100}%)`,
              height: `calc(var(--bezel) + var(--gap) - ${clear} + ${((64 - voltage.y) / 64) * 100}%)`,
            }}
          />
          <Dot {...port} />
          <Dot {...voltage} />
        </div>
      </div>
      <span aria-hidden="true" className={label}>
        Port voltage
      </span>
    </figure>
  );
}
