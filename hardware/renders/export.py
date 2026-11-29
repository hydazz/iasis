"""Export render assets in board coordinates (mm)."""

import math
from pathlib import Path

from build123d import (
    Align,
    BoundBox,
    Box,
    Compound,
    GeomType,
    Pos,
    Rectangle,
    RectangleRounded,
    Vector,
    export_stl,
    extrude,
)
from build123d.topology.shape_core import Shape

from iasis_case import case

OUT = Path(__file__).resolve().parents[2] / "build" / "renders"
SEAM_DEPTH, SEAM_HEIGHT = 0.1, 0.12


def seam(lay: case.Layout, shell: Shape) -> Shape:
    """Cut a seam between the tray and lid in the fused mesh."""
    outer = extrude(RectangleRounded(lay.length, lay.width, lay.corner_r), SEAM_HEIGHT)
    inner = extrude(
        RectangleRounded(
            lay.length - 2 * SEAM_DEPTH, lay.width - 2 * SEAM_DEPTH, lay.corner_r - SEAM_DEPTH
        ),
        SEAM_HEIGHT,
    )
    return shell - Pos(0, 0, lay.split - SEAM_HEIGHT / 2) * (outer - inner)


def screen(lay: case.Layout, face: float) -> dict[str, Shape]:
    x, y, width, height, thickness = case.OLED.glass
    glass = Box(width, height, thickness, align=(Align.CENTER, Align.CENTER, Align.MIN))
    active_x, active_y, active_width, active_height = case.OLED.active
    picture = Pos(active_x, active_y, thickness + 0.01) * Rectangle(active_width, active_height)
    place = Pos(lay.display_x, 0, face)
    return {"glass": place * Pos(x, y, 0) * glass, "picture": place * picture}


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
    lay, tray, covers = case.assemble()
    hub, plain = covers["display"], covers["passive"]
    mount = hub.display_mount
    assert mount is not None

    # Fill the pin holes to keep light from leaking through the lid.
    shell = tray + hub.part + Compound(mount.pilots)
    shapes: dict[str, Shape] = {
        "button": lay.button,
        "hub": seam(lay, shell),
        "hub-lettering": hub.markings,
        **screen(lay, mount.face),
        "tray": tray,
        "lid": plain.part,
        "lid-lettering": plain.markings,
    }
    for name, shape in shapes.items():
        export_stl(shape, OUT / f"{name}.stl", tolerance=0.01, angular_tolerance=0.1)
    status, *ports = (light(lay.board.box(ref)) for ref in case.LIGHTS)
    write_ply("status-light", [status])
    write_ply("port-lights", ports)
    write_ply("edges", *edges(tray, plain.part, lay.button))


if __name__ == "__main__":
    main()
