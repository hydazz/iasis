import { siApple } from "simple-icons";
import { CanvasTexture, SRGBColorSpace } from "three";

import plugIcon from "../../../../apps/macos/Iasis/Assets.xcassets/MenuBar.imageset/iasis.svg?raw";

export type ScreenKind = "phone" | "tablet" | "laptop";

export type ScreenState =
  | { show: "off" }
  | { show: "logo"; progress: number }
  | { show: "hello" }
  | { show: "setup"; step: 0 | 1 | 2 }
  | { show: "home" }
  | { show: "app" };

export const setupScreens: readonly ScreenState[] = [
  { show: "hello" },
  { show: "setup", step: 0 },
  { show: "setup", step: 1 },
  { show: "setup", step: 2 },
];

// Lucide paths in their original 24-unit viewBox.
const setupIcons = [
  [
    "M22 12a10 10 0 1 1-20 0 10 10 0 1 1 20 0",
    "M12 2a14.5 14.5 0 0 0 0 20 14.5 14.5 0 0 0 0-20",
    "M2 12h20",
  ],
  [
    "M3.85 8.62a4 4 0 0 1 4.78-4.77 4 4 0 0 1 6.74 0 4 4 0 0 1 4.78 4.78 4 4 0 0 1 0 6.74 4 4 0 0 1-4.77 4.78 4 4 0 0 1-6.75 0 4 4 0 0 1-4.78-4.77 4 4 0 0 1 0-6.76Z",
    "m16 9-5.5 5.5L8 12",
  ],
  [
    "M6 2h12a2 2 0 0 1 2 2v16a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2z",
    "M9 22v-3a1 1 0 0 1 1-1h4a1 1 0 0 1 1 1v3",
    "M8 6h.01M12 6h.01M16 6h.01M8 10h.01M12 10h.01M16 10h.01M8 14h.01M12 14h.01M16 14h.01",
  ],
] as const;

const appColours = [
  "#34c759",
  "#0a84ff",
  "#ff9f0a",
  "#ff375f",
  "#5e5ce6",
  "#64d2ff",
  "#ffd60a",
  "#bf5af2",
  "#30d158",
  "#ff6961",
];

const wallpapers: Record<ScreenKind, [string, string, string]> = {
  phone: ["#ff8a5c", "#f04a8c", "#5b4bdb"],
  tablet: ["#4fd1c5", "#3b82f6", "#7c3aed"],
  laptop: ["#38bdf8", "#6366f1", "#1e1b4b"],
};

const sans = '"Geist Variable", ui-sans-serif, system-ui, sans-serif';

function roundRect(
  ctx: CanvasRenderingContext2D,
  x: number,
  y: number,
  w: number,
  h: number,
  r: number,
) {
  ctx.beginPath();
  ctx.roundRect(x, y, w, h, r);
}

function icon(
  ctx: CanvasRenderingContext2D,
  paths: readonly string[],
  cx: number,
  cy: number,
  size: number,
) {
  ctx.save();
  ctx.translate(cx - size / 2, cy - size / 2);
  ctx.scale(size / 24, size / 24);
  ctx.lineWidth = 1.75;
  ctx.lineCap = "round";
  ctx.lineJoin = "round";
  for (const d of paths) ctx.stroke(new Path2D(d));
  ctx.restore();
}

let apple: Path2D | undefined;
const applePath = () => (apple ??= new Path2D(siApple.path));

function appleLogo(ctx: CanvasRenderingContext2D, cx: number, cy: number, size: number) {
  ctx.save();
  ctx.translate(cx - size / 2, cy - size / 2);
  ctx.scale(size / 24, size / 24);
  ctx.fill(applePath());
  ctx.restore();
}

function wallpaper(ctx: CanvasRenderingContext2D, w: number, h: number, kind: ScreenKind) {
  const [a, b, c] = wallpapers[kind];
  const fill = ctx.createLinearGradient(0, 0, w * 0.6, h);
  fill.addColorStop(0, a);
  fill.addColorStop(0.5, b);
  fill.addColorStop(1, c);
  ctx.fillStyle = fill;
  ctx.fillRect(0, 0, w, h);
}

function home(ctx: CanvasRenderingContext2D, w: number, h: number, kind: ScreenKind) {
  wallpaper(ctx, w, h, kind);
  if (kind === "laptop") {
    ctx.fillStyle = "rgb(255 255 255 / 55%)";
    ctx.fillRect(0, 0, w, h * 0.045);
    const size = h * 0.085;
    const gap = size * 0.25;
    const count = 8;
    const width = count * size + (count + 1) * gap;
    ctx.fillStyle = "rgb(255 255 255 / 40%)";
    roundRect(ctx, (w - width) / 2, h - size - gap * 3, width, size + gap * 2, size * 0.35);
    ctx.fill();
    for (let i = 0; i < count; i++) {
      ctx.fillStyle = appColours[i % appColours.length];
      roundRect(
        ctx,
        (w - width) / 2 + gap + i * (size + gap),
        h - size - gap * 2,
        size,
        size,
        size * 0.24,
      );
      ctx.fill();
    }
    return;
  }
  const columns = 4;
  const rows = kind === "phone" ? 5 : 4;
  const size = w * (kind === "phone" ? 0.15 : 0.11);
  const gapX = (w - columns * size) / (columns + 1);
  const top = h * 0.09;
  const gapY = kind === "phone" ? size * 0.62 : size * 0.9;
  for (let row = 0; row < rows; row++) {
    for (let column = 0; column < columns; column++) {
      ctx.fillStyle = appColours[(row * 3 + column * 7) % appColours.length];
      roundRect(
        ctx,
        gapX + column * (size + gapX),
        top + row * (size + gapY),
        size,
        size,
        size * 0.24,
      );
      ctx.fill();
    }
  }
  ctx.fillStyle = "rgb(255 255 255 / 32%)";
  const dock = size + gapX * 0.8;
  roundRect(ctx, gapX * 0.5, h - dock - gapX * 0.5, w - gapX, dock, dock * 0.36);
  ctx.fill();
  for (let column = 0; column < columns; column++) {
    ctx.fillStyle = appColours[(column * 3 + 1) % appColours.length];
    roundRect(ctx, gapX + column * (size + gapX), h - dock - gapX * 0.1, size, size, size * 0.24);
    ctx.fill();
  }
}

function setup(ctx: CanvasRenderingContext2D, w: number, h: number, step: 0 | 1 | 2) {
  ctx.fillStyle = "#ffffff";
  ctx.fillRect(0, 0, w, h);
  const unit = Math.min(w, h);
  ctx.strokeStyle = "#0a84ff";
  icon(ctx, setupIcons[step], w / 2, h * 0.34, unit * 0.34);
  ctx.fillStyle = "#d4d4d8";
  for (const [y, width] of [
    [0.52, 0.56],
    [0.57, 0.4],
  ]) {
    roundRect(ctx, (w - w * width) / 2, h * y, w * width, unit * 0.035, unit * 0.02);
    ctx.fill();
  }
  ctx.fillStyle = "#0a84ff";
  roundRect(ctx, w * 0.12, h * 0.84, w * 0.76, unit * 0.13, unit * 0.065);
  ctx.fill();
}

function hello(ctx: CanvasRenderingContext2D, w: number, h: number) {
  ctx.fillStyle = "#f5f5f7";
  ctx.fillRect(0, 0, w, h);
  const size = Math.min(w * 0.34, h * 0.3);
  ctx.font = `italic 300 ${size}px "Snell Roundhand", "Segoe Script", cursive`;
  ctx.textAlign = "center";
  ctx.textBaseline = "middle";
  const ink = ctx.createLinearGradient(w * 0.2, 0, w * 0.8, 0);
  ink.addColorStop(0, "#2f7bff");
  ink.addColorStop(0.5, "#b44dff");
  ink.addColorStop(1, "#ff4f7b");
  ctx.fillStyle = ink;
  ctx.fillText("sup", w / 2, h / 2);
}

function logo(ctx: CanvasRenderingContext2D, w: number, h: number, progress: number) {
  ctx.fillStyle = "#000000";
  ctx.fillRect(0, 0, w, h);
  const unit = Math.min(w, h);
  ctx.fillStyle = "#ffffff";
  appleLogo(ctx, w / 2, h * 0.45, unit * 0.26);
  const width = unit * 0.5;
  const height = Math.max(3, unit * 0.022);
  const x = (w - width) / 2;
  const y = h * 0.45 + unit * 0.25;
  ctx.fillStyle = "rgb(255 255 255 / 28%)";
  roundRect(ctx, x, y, width, height, height / 2);
  ctx.fill();
  ctx.fillStyle = "#ffffff";
  roundRect(ctx, x, y, Math.max(height, width * progress), height, height / 2);
  ctx.fill();
}

let plug: Path2D | undefined;
// The Mac menu bar icon uses a 19 × 18 viewBox.
const plugPath = () => (plug ??= new Path2D(/ d="([^"]+)"/.exec(plugIcon)?.[1] ?? ""));

const wordmark = (size: number) => `670 ${size}px ${sans}`;

function app(ctx: CanvasRenderingContext2D, w: number, h: number) {
  wallpaper(ctx, w, h, "laptop");
  const x = w * 0.17;
  const y = h * 0.16;
  const width = w * 0.66;
  const height = h * 0.68;
  ctx.fillStyle = "#fbfbfb";
  roundRect(ctx, x, y, width, height, h * 0.03);
  ctx.fill();
  const bar = height * 0.13;
  ["#ff5f57", "#febc2e", "#28c840"].forEach((colour, i) => {
    ctx.fillStyle = colour;
    ctx.beginPath();
    ctx.arc(x + bar * (0.6 + i * 0.45), y + bar / 2, bar * 0.14, 0, Math.PI * 2);
    ctx.fill();
  });
  const size = height * 0.24;
  ctx.font = wordmark(size);
  ctx.letterSpacing = `${-0.087 * size}px`;
  const mark = size * 0.86;
  const gap = size * 0.22;
  const left = x + (width - mark - gap - ctx.measureText("iasis").width) / 2;
  const middle = y + (bar + height) / 2;
  ctx.fillStyle = "#191919";
  ctx.save();
  ctx.translate(left, middle - (mark * 18) / 19 / 2);
  ctx.scale(mark / 19, mark / 19);
  ctx.fill(plugPath());
  ctx.restore();
  ctx.textBaseline = "alphabetic";
  ctx.fillText("iasis", left + mark + gap, middle + size * 0.27);
  ctx.letterSpacing = "0px";
}

function keyOf(state: ScreenState) {
  switch (state.show) {
    case "logo":
      return `logo${Math.round(state.progress * 120)}`;
    case "setup":
      return `setup${state.step}`;
    default:
      return state.show;
  }
}

export class Screen {
  readonly texture: CanvasTexture;
  private readonly ctx: CanvasRenderingContext2D;
  private key = "";

  constructor(
    readonly kind: ScreenKind,
    private readonly width: number,
    private readonly height: number,
  ) {
    const canvas = document.createElement("canvas");
    canvas.width = width;
    canvas.height = height;
    const ctx = canvas.getContext("2d");
    if (!ctx) throw new Error("2D canvas unavailable");
    this.ctx = ctx;
    this.texture = new CanvasTexture(canvas);
    this.texture.colorSpace = SRGBColorSpace;
    this.texture.anisotropy = 4;
  }

  show(state: ScreenState) {
    const key = keyOf(state);
    if (key === this.key) return;
    // Repaint the canvas once the web font replaces the fallback.
    this.key = state.show === "app" && !document.fonts.check(wordmark(16)) ? "" : key;
    const { ctx, width: w, height: h, kind } = this;
    ctx.clearRect(0, 0, w, h);
    switch (state.show) {
      case "off":
        ctx.fillStyle = "#000000";
        ctx.fillRect(0, 0, w, h);
        break;
      case "logo":
        logo(ctx, w, h, state.progress);
        break;
      case "hello":
        hello(ctx, w, h);
        break;
      case "setup":
        setup(ctx, w, h, state.step);
        break;
      case "home":
        home(ctx, w, h, kind);
        break;
      case "app":
        app(ctx, w, h);
        break;
    }
    this.texture.needsUpdate = true;
  }

  dispose() {
    this.texture.dispose();
  }
}
