"""Export a GLB of each chip and nearby parts, plus its top-layer copper as JSON."""

import itertools
import json
import math
import os
import re
import shutil
import subprocess
from pathlib import Path

SITE = Path(__file__).resolve().parent.parent
ROOT = SITE.parent
BOARD = ROOT / "hardware/boards/iasis/iasis.kicad_pcb"
BUILD = ROOT / "build/chips"
MODELS = SITE / "src/assets/models"
KICAD_CLI = os.environ.get("KICAD_CLI", "kicad-cli")

# Distances are in mm from the chip centre. All pad centres of a part must fit inside
# the radius. Copper is clipped to a rectangle with half-extents given by reach.
CHIPS = {
    "rp2354": {
        "ref": "U1101",
        "parts": 9.6,
        "reach": (34, 28),
        "groups": {
            "usb-c": r"P\d_(CC_FAULT_MCU|ORIENTATION|PD_IRQ_N)|MCU_I2C_(SDA|SCL)",
            "power": r"P\d_(HOST_EN_REQ|CHARGE_EN_REQ|POWER_FAULT_N)|HOST_BUDGET_FAULT_N",
            "sensing": r"P\d_VBUS_ADC|VSYS_SENSE",
            # The screen and PD controllers share I²C.
            "controls": r"LED_DATA|BUTTON_N|MCU_I2C_(SDA|SCL)",
        },
    },
    "usb7206c": {
        "ref": "U201",
        "parts": 9.6,
        "reach": (34, 28),
        "groups": {
            "devices": r"P\d_(USB2_D|TX_RAW|TX|RX)_[NP]",
            "host": r"HUB_(D|RX)_[NP]|UP_TX_[NP]|HUB_UP_VBUS",
            "rp2354": r"MCU_USB_D_[NP]|HUB_(SCL|SDA|RESET_N)",
        },
    },
}

TOKEN = re.compile(r'\(|\)|"(?:[^"\\]|\\.)*"|[^\s()"]+')


def parse(text):
    stack = [[]]
    for match in TOKEN.finditer(text):
        token = match.group()
        if token == "(":
            stack.append([])
        elif token == ")":
            node = stack.pop()
            stack[-1].append(node)
        else:
            stack[-1].append(token[1:-1] if token[0] == '"' else token)
    return stack[0][0]


def children(node, key):
    return [child for child in node if isinstance(child, list) and child and child[0] == key]


def optional_child(node, key):
    found = children(node, key)
    return found[0] if found else None


def child(node, key):
    found = optional_child(node, key)
    if found is None:
        raise ValueError(f"Missing {key} in KiCad {node[0]}")
    return found


def point(node, key):
    found = child(node, key)
    return float(found[1]), float(found[2])


def reference(footprint):
    return next(p[2] for p in children(footprint, "property") if p[1] == "Reference")


def rotate(x, y, degrees):
    # KiCad turns counterclockwise on screen, with y pointing down.
    a = math.radians(degrees)
    return x * math.cos(a) + y * math.sin(a), -x * math.sin(a) + y * math.cos(a)


def pads(footprint):
    x0, y0 = point(footprint, "at")
    at = child(footprint, "at")
    turn = float(at[3]) if len(at) > 3 else 0
    for pad in children(footprint, "pad"):
        layers = child(pad, "layers")[1:]
        if "F.Cu" not in layers and "*.Cu" not in layers:
            continue
        pad_at = child(pad, "at")
        dx, dy = rotate(float(pad_at[1]), float(pad_at[2]), turn)
        width, height = point(pad, "size")
        shape = pad[3]
        ratio = optional_child(pad, "roundrect_rratio")
        rounding = {"circle": 0.5, "oval": 0.5, "roundrect": float(ratio[1]) if ratio else 0}
        net = optional_child(pad, "net")
        yield {
            "x": x0 + dx,
            "y": y0 + dy,
            "width": width,
            "height": height,
            "angle": float(pad_at[3]) if len(pad_at) > 3 else 0,
            "rounding": rounding.get(shape, 0),
            "net": net[1] if net else "",
        }


def clip(a, b, reach):
    """Clip a segment to the rectangle centred on the chip."""
    (ax, ay), (bx, by) = a, b
    dx, dy = bx - ax, by - ay
    start, end = 0.0, 1.0
    for along, offset, limit in ((dx, ax, reach[0]), (dy, ay, reach[1])):
        for direction in (-1, 1):
            # Bound t so direction * (offset + t * along) <= limit.
            slope, room = direction * along, limit - direction * offset
            if slope == 0:
                if room < 0:
                    return None
            elif slope > 0:
                end = min(end, room / slope)
            else:
                start = max(start, room / slope)
    if start >= end:
        return None
    return (ax + dx * start, ay + dy * start), (ax + dx * end, ay + dy * end)


def arc_points(start, mid, end):
    """Points along the circle through start, mid and end, about 0.25 mm apart."""
    (ax, ay), (bx, by), (cx, cy) = start, mid, end
    d = 2 * (ax * (by - cy) + bx * (cy - ay) + cx * (ay - by))
    if abs(d) < 1e-9:
        return [start, end]
    ux = (
        (ax * ax + ay * ay) * (by - cy)
        + (bx * bx + by * by) * (cy - ay)
        + (cx * cx + cy * cy) * (ay - by)
    ) / d
    uy = (
        (ax * ax + ay * ay) * (cx - bx)
        + (bx * bx + by * by) * (ax - cx)
        + (cx * cx + cy * cy) * (bx - ax)
    ) / d
    radius = math.hypot(ax - ux, ay - uy)
    first = math.atan2(ay - uy, ax - ux)
    middle = math.atan2(by - uy, bx - ux)
    last = math.atan2(cy - uy, cx - ux)
    sweep = (last - first) % math.tau
    if (middle - first) % math.tau > sweep:
        sweep -= math.tau
    steps = max(2, math.ceil(abs(sweep) * radius / 0.25))
    return [
        (
            ux + radius * math.cos(first + sweep * i / steps),
            uy + radius * math.sin(first + sweep * i / steps),
        )
        for i in range(steps + 1)
    ]


def model_dir():
    """Fall back to the model library in the macOS app bundle."""
    if "KICAD10_3DMODEL_DIR" in os.environ:
        return os.environ["KICAD10_3DMODEL_DIR"]
    cli = shutil.which(KICAD_CLI)
    if cli is None:
        raise FileNotFoundError(f"Cannot find KiCad executable {KICAD_CLI!r}")
    return str(Path(cli).resolve().parents[1] / "SharedSupport/3dmodels")


def export(name, chip, board):
    footprints = {reference(f): f for f in children(board, "footprint")}
    origin = point(footprints[chip["ref"]], "at")
    groups = {key: re.compile(pattern) for key, pattern in chip["groups"].items()}
    names = list(groups)

    def group(net):
        """Return the group bitmask in JSON array order."""
        short = net.rsplit("/", 1)[-1]
        return sum(1 << i for i, p in enumerate(groups.values()) if p.fullmatch(short))

    def local(x, y):
        return x - origin[0], y - origin[1]

    def within(x, y, radius):
        dx, dy = local(x, y)
        return math.hypot(dx, dy) <= radius

    reach = chip["reach"]

    def inside(x, y):
        dx, dy = local(x, y)
        return abs(dx) <= reach[0] and abs(dy) <= reach[1]

    parts = []
    copper = {"pads": [], "tracks": [], "vias": []}
    for ref, footprint in footprints.items():
        if child(footprint, "layer")[1] != "F.Cu":
            continue
        attributes = optional_child(footprint, "attr") or []
        if "dnp" in attributes:
            continue
        found = list(pads(footprint))
        if not found or not all(within(p["x"], p["y"], chip["parts"]) for p in found):
            continue
        parts.append(ref)
        # A visible part model stands in for solder coverage in the render.
        soldered = int(any(not optional_child(m, "hide") for m in children(footprint, "model")))
        for p in found:
            x, y = local(p["x"], p["y"])
            copper["pads"].append(
                [
                    x,
                    y,
                    p["width"],
                    p["height"],
                    p["angle"],
                    p["rounding"],
                    group(p["net"]),
                    soldered,
                ]
            )

    for kind in ("segment", "arc"):
        for track in children(board, kind):
            if child(track, "layer")[1] != "F.Cu":
                continue
            ends = [point(track, "start"), point(track, "end")]
            if kind == "arc":
                ends = arc_points(ends[0], point(track, "mid"), ends[1])
            width = float(child(track, "width")[1])
            lit = group(child(track, "net")[1])
            for a, b in itertools.pairwise(ends):
                kept = clip(local(*a), local(*b), reach)
                if kept:
                    copper["tracks"].append([*kept[0], *kept[1], width, lit])
    for via in children(board, "via"):
        x, y = point(via, "at")
        if inside(x, y):
            size = float(child(via, "size")[1])
            drill = float(child(via, "drill")[1])
            copper["vias"].append([*local(x, y), size, drill, group(child(via, "net")[1])])

    def tidy(value):
        return round(value, 3) if isinstance(value, float) else value

    at = child(footprints[chip["ref"]], "at")
    data = {
        "ref": chip["ref"],
        "angle": float(at[3]) if len(at) > 3 else 0,
        "parts": chip["parts"],
        "reach": list(reach),
        "groups": names,
        **{key: [[tidy(v) for v in row] for row in rows] for key, rows in copper.items()},
    }
    (MODELS / f"{name}.json").write_text(json.dumps(data, separators=(",", ":")) + "\n")

    raw = BUILD / f"{name}.glb"
    subprocess.run(
        [
            KICAD_CLI,
            "pcb",
            "export",
            "glb",
            "--force",
            "--no-board-body",
            "--no-dnp",
            "--component-filter",
            ",".join(parts),
            "--user-origin",
            f"{origin[0]}x{origin[1]}mm",
            "--define-var",
            f"KICAD10_3DMODEL_DIR={model_dir()}",
            "--output",
            str(raw),
            str(BOARD),
        ],
        check=True,
    )
    subprocess.run(
        ["gltfpack", "-i", str(raw), "-o", str(MODELS / f"{name}.glb"), "-kn", "-si", "0.5"],
        check=True,
    )


def main():
    BUILD.mkdir(parents=True, exist_ok=True)
    board = parse(BOARD.read_text())
    for name, chip in CHIPS.items():
        export(name, chip, board)


if __name__ == "__main__":
    main()
