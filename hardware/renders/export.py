"""Export render assets in board coordinates (mm)."""

import math
from pathlib import Path

from build123d import (
    BoundBox,
    Compound,
    GeomType,
    Vector,
    export_stl,
)
from build123d.topology.shape_core import Shape

from iasis_case import case

OUT = Path(__file__).resolve().parents[2] / "build" / "renders"


def light(box: BoundBox) -> Vector:
    """The middle of a side-firing LED's lit face."""
    return Vector(box.center().X, box.min.Y, box.center().Z)


def edges(*shapes: Shape) -> tuple[list[Vector], list[tuple[int, int]]]:
    points: list[Vector] = []
    lines: list[tuple[int, int]] = []
    for edge in (edge for shape in shapes for edge in shape.edges()):
        steps = 1 if edge.geom_type == GeomType.LINE else max(8, math.ceil(edge.length / 0.5))
        lines += [(len(points) + i, len(points) + i + 1) for i in range(steps)]
        points += edge.positions([i / steps for i in range(steps + 1)])
    return points, lines


def write_ply(name: str, points: list[Vector], lines: list[tuple[int, int]] | None = None) -> None:
    rows = ["ply", "format ascii 1.0", f"element vertex {len(points)}"]
    rows += [f"property float {axis}" for axis in "xyz"]
    if lines:
        rows += [f"element edge {len(lines)}", "property int vertex1", "property int vertex2"]
    rows += ["end_header", *(f"{p.X:.4f} {p.Y:.4f} {p.Z:.4f}" for p in points)]
    rows += [f"{a} {b}" for a, b in lines or ()]
    (OUT / f"{name}.ply").write_text("\n".join([*rows, ""]))


def main() -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    a = case.assemble(case.mainboard_layout())
    lay, hub, plain = a.lay, a.lids["oled"], a.lids["plain"]
    display_lid = Compound([hub.part, *case.display_pins(lay)])
    shapes: dict[str, Shape] = {
        "button": a.cap,
        "led-bracket": a.bracket,
        "hub": Compound([a.base, display_lid]),
        "glass": lay.display.glass,
        "picture": lay.display.active,
        "display-pcb": lay.display.pcb,
        "display-components": lay.display.components,
        "display-flex": lay.display.flex,
        "tray": a.base,
        "display-lid": display_lid,
        "hub-lettering": hub.markings,
        "lid-lettering": plain.markings,
        "mainboard": lay.board.body,
        "lid": plain.part,
    }
    for name, shape in shapes.items():
        export_stl(shape, OUT / f"{name}.stl", tolerance=0.01, angular_tolerance=0.1)
    status, *ports = (light(lay.board.box(ref)) for ref in case.LIGHTS)
    write_ply("status-light", [status])
    write_ply("port-lights", ports)
    write_ply("edges", *edges(a.base, plain.part, a.cap, a.bracket))


if __name__ == "__main__":
    main()
