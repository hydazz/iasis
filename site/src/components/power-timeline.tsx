import { ChevronsUpDown, PanelRight, Share, Square } from "lucide-react";
import { useEffect, useRef, useState } from "react";

import { Card, CardHeader, CardTitle } from "@/components/ui/card";
import { cn } from "@/lib/utils";

import chrome from "./host-software.module.css";
import styles from "./power-timeline.module.css";

// Seconds on the trace and volts on its scale.
const range = 10;
const scale = 24;
const high = 20.05;
const low = 5.08;

// A power cycle on a 20 V contract, in seconds before now.
const off = -8.6;
const attached = -6.1;
const raised = -5.35;
const events = [
  { at: off, label: "Power disabled" },
  { at: off, label: "Contract ended" },
  { at: -6.3, label: "Power enabled" },
  { at: attached, label: "CC1 attached" },
  { at: -5.85, label: "5 V 3 A contract", volts: 5 },
  { at: -5.5, label: "20 V 1.5 A contract", volts: 20 },
  { at: -3.6, label: "USB 2 enumerated" },
];

function volts(t: number) {
  if (t < off) return high;
  if (t < attached) return high * Math.exp((off - t) / 0.12);
  if (t < raised) return low * Math.min(1, (t - attached) / 0.06);
  return Math.min(high, low + ((t - raised) / 0.22) * (high - low));
}

const trace = Array.from({ length: 501 }, (_, i) => {
  const t = (i / 500 - 1) * range;
  return `${i * 2},${(100 * (1 - volts(t) / scale)).toFixed(2)}`;
}).join(" ");

const position = (t: number) => 1 + t / range;

// The wall clock at the right edge of the trace.
const now = Date.UTC(2026, 0, 1, 14, 32, 7, 418);

function clock(t: number) {
  return new Date(now + t * 1000).toISOString().slice(11, 23);
}

type Note = { first: number; last: number; title: string; left: number; width: number };

// Labels that would overlap merge, as they do in the app.
function annotate(width: number): Note[] {
  const notes: Note[] = [];
  events.forEach((event, last) => {
    let first = last;
    for (;;) {
      const members = events.slice(first, last + 1);
      const contracts = members.flatMap(({ volts: v }) => v ?? []);
      const named = contracts.length > 1 ? `PD ${contracts.join(" → ")} V` : members[0].label;
      const extra = members.length - Math.max(1, contracts.length > 1 ? contracts.length : 1);
      const title = extra > 0 ? `${named} +${extra}` : named;
      const size = Math.min(width, title.length * 6.2 + 14);
      const centre = ((position(events[first].at) + position(event.at)) / 2) * width;
      const left = Math.min(Math.max(0, centre - size / 2), width - size);
      const previous = notes.at(-1);
      if (previous && previous.left + previous.width + 6 > left) {
        first = previous.first;
        notes.pop();
      } else {
        notes.push({ first, last, title, left, width: size });
        break;
      }
    }
  });
  return notes;
}

export function PowerTimeline({ className }: { className?: string }) {
  const plot = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(480);
  const [selected, setSelected] = useState<number>();
  useEffect(() => {
    if (!plot.current) return undefined;
    const observer = new ResizeObserver(([entry]) => setWidth(entry.contentRect.width));
    observer.observe(plot.current);
    return () => observer.disconnect();
  }, []);
  const x = (t: number) => position(t) * width;

  return (
    <Card
      className={cn(chrome.window, styles.window, className)}
      role="group"
      aria-label="Power Timeline preview"
    >
      <CardHeader className={chrome.bar}>
        <span className={chrome.lamps} aria-hidden="true">
          <i />
          <i />
          <i />
        </span>
        <div className={chrome.titles}>
          <CardTitle className={chrome.appTitle}>Workbench · Port 4</CardTitle>
        </div>
        <span className={cn(chrome.tools, styles.tools)} aria-hidden="true">
          <span>
            {range} s <ChevronsUpDown />
          </span>
          <Square />
          <Share />
          <PanelRight />
        </span>
      </CardHeader>
      <div className={styles.body}>
        <div className={styles.plot}>
          <div className={styles.heading}>
            <strong>Voltage</strong>
            <span>{high} V</span>
          </div>
          <div className={styles.chart}>
            <ol className={styles.volts} aria-hidden="true">
              {[20, 15, 10, 5, 0].map((tick) => (
                <li key={tick} style={{ top: `${100 * (1 - tick / scale)}%` }}>
                  {tick}
                </li>
              ))}
            </ol>
            <div ref={plot} className={styles.area}>
              <div className={styles.strip}>
                <svg aria-hidden="true">
                  {annotate(width).map(({ first, last, left, width: size }) => {
                    const middle = left + size / 2;
                    const from = x(events[first].at);
                    const to = x(events[last].at);
                    return (
                      <path
                        key={first}
                        d={`M${middle} 24L${(from + to) / 2} 33M${from} 33H${to}${events
                          .slice(first, last + 1)
                          .map(({ at }) => `M${x(at)} 33V44`)
                          .join("")}`}
                      />
                    );
                  })}
                </svg>
                {annotate(width).map(({ first, last, title, left, width: size }) => (
                  <button
                    key={first}
                    type="button"
                    style={{ left, width: size }}
                    aria-pressed={selected !== undefined && selected >= first && selected <= last}
                    onClick={() => setSelected(first)}
                  >
                    {title}
                  </button>
                ))}
              </div>
              <svg
                className={styles.trace}
                viewBox="0 0 1000 100"
                preserveAspectRatio="none"
                role="img"
                aria-label="Port voltage falling to 0 V, returning at 5 V and rising to 20 V"
              >
                {[20, 15, 10, 5, 0].map((tick) => (
                  <line
                    key={tick}
                    x2="1000"
                    y1={100 * (1 - tick / scale)}
                    y2={100 * (1 - tick / scale)}
                  />
                ))}
                {[0, 1, 2, 3, 4, 5].map((tick) => (
                  <line key={tick} x1={tick * 200} x2={tick * 200} y2="100" />
                ))}
                {selected !== undefined && (
                  <line
                    className={styles.rule}
                    x1={position(events[selected].at) * 1000}
                    x2={position(events[selected].at) * 1000}
                    y2="100"
                  />
                )}
                <polyline points={trace} />
              </svg>
              <ol className={styles.seconds} aria-hidden="true">
                {[0, 1, 2, 3, 4, 5].map((tick) => (
                  <li key={tick}>{(tick - 5) * (range / 5)} s</li>
                ))}
              </ol>
            </div>
          </div>
        </div>
        <div className={styles.events}>
          <strong>Events</strong>
          <ol>
            {events.map(({ at, label }, i) => (
              <li key={label}>
                <button type="button" aria-pressed={selected === i} onClick={() => setSelected(i)}>
                  <time>{clock(at)}</time>
                  {label}
                </button>
              </li>
            ))}
          </ol>
        </div>
      </div>
    </Card>
  );
}
