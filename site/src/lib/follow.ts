export const followRange = { yaw: 0.17, pitch: 0.085 };
const rate = 4;

const pointerQuery =
  "(hover: hover) and (pointer: fine) and (prefers-reduced-motion: no-preference)";

export class Follow {
  // Radians. Positive yaw turns the front to the right, positive pitch turns it down.
  yaw = 0;
  pitch = 0;
  private aimYaw = 0;
  private aimPitch = 0;
  private readonly listeners = new AbortController();

  constructor(node: HTMLElement, moved: () => void) {
    const query = matchMedia(pointerQuery);
    const { signal } = this.listeners;
    const aim = (x: number, y: number) => {
      this.aimYaw = Math.max(-1, Math.min(x, 1)) * followRange.yaw;
      this.aimPitch = Math.max(-1, Math.min(y, 1)) * followRange.pitch;
      moved();
    };
    node.addEventListener(
      "pointermove",
      (event) => {
        if (!query.matches || event.pointerType !== "mouse") return;
        const bounds = node.getBoundingClientRect();
        aim(
          ((event.clientX - bounds.left) / bounds.width) * 2 - 1,
          ((event.clientY - bounds.top) / bounds.height) * 2 - 1,
        );
      },
      { signal },
    );
    node.addEventListener("pointerleave", () => aim(0, 0), { signal });
    query.addEventListener("change", () => aim(0, 0), { signal });
  }

  step(delta: number) {
    const ease = 1 - Math.exp(-rate * Math.min(delta, 0.1));
    this.yaw += (this.aimYaw - this.yaw) * ease;
    this.pitch += (this.aimPitch - this.pitch) * ease;
    if (Math.abs(this.aimYaw - this.yaw) + Math.abs(this.aimPitch - this.pitch) > 1e-4) return true;
    this.yaw = this.aimYaw;
    this.pitch = this.aimPitch;
    return false;
  }

  dispose() {
    this.listeners.abort();
  }
}

// Exponential drag, per second.
const coast = 4;
// Idle spin in radians per second, after a pause in seconds.
const drift = 0.14;
const pause = 1.5;

export class Spin {
  yaw = 0;
  readonly pitch = 0;
  private velocity = 0;
  private idle = pause;
  private drag: { x: number; time: number } | null = null;
  private readonly still = matchMedia("(prefers-reduced-motion: reduce)");
  private readonly listeners = new AbortController();

  constructor(node: HTMLElement, moved: () => void) {
    const { still } = this;
    const { signal } = this.listeners;
    node.addEventListener(
      "pointerdown",
      (event) => {
        if (!event.isPrimary || event.button !== 0) return;
        node.setPointerCapture(event.pointerId);
        this.drag = { x: event.clientX, time: event.timeStamp };
        this.velocity = 0;
        this.idle = 0;
      },
      { signal },
    );
    node.addEventListener(
      "pointermove",
      (event) => {
        const { drag } = this;
        if (!drag || !event.isPrimary) return;
        const turn = ((event.clientX - drag.x) / node.clientWidth) * Math.PI;
        const seconds = Math.max((event.timeStamp - drag.time) / 1000, 1 / 120);
        this.yaw += turn;
        this.velocity = 0.6 * this.velocity + 0.4 * (turn / seconds);
        this.idle = 0;
        this.drag = { x: event.clientX, time: event.timeStamp };
        moved();
      },
      { signal },
    );
    const release = (event: PointerEvent) => {
      if (!this.drag || !event.isPrimary) return;
      // A pause before release cancels the flick.
      if (still.matches || event.timeStamp - this.drag.time > 80) this.velocity = 0;
      this.drag = null;
      moved();
    };
    node.addEventListener("pointerup", release, { signal });
    node.addEventListener("pointercancel", release, { signal });
    node.addEventListener(
      "keydown",
      (event) => {
        const direction = event.key === "ArrowRight" ? 1 : event.key === "ArrowLeft" ? -1 : 0;
        if (!direction) return;
        event.preventDefault();
        this.idle = 0;
        if (still.matches) this.yaw += (direction * Math.PI) / 4;
        else this.velocity = (direction * coast * Math.PI) / 4;
        moved();
      },
      { signal },
    );
  }

  // Request more frames for a flick. Idle spin uses frames the scene already renders.
  step(delta: number) {
    if (this.drag) return false;
    const seconds = Math.min(delta, 0.1);
    this.idle += seconds;
    if (!this.still.matches)
      this.yaw += drift * seconds * Math.min(Math.max(this.idle - pause, 0), 1);
    if (this.velocity === 0) return false;
    const left = Math.exp(-coast * seconds);
    this.yaw += (this.velocity * (1 - left)) / coast;
    this.velocity *= left;
    if (Math.abs(this.velocity) > 0.02) return true;
    this.velocity = 0;
    return false;
  }

  dispose() {
    this.listeners.abort();
  }
}
