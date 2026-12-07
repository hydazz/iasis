"""Check case fit, cable access and assembly clearances against the populated PCB."""

from itertools import combinations

from build123d import (
    BoundBox,
    Box,
    Circle,
    Compound,
    Cylinder,
    Face,
    Part,
    Pos,
    Rectangle,
    RectangleRounded,
    RegularPolygon,
    Rot,
    extrude,
)
from build123d.topology.shape_core import Shape

from . import battery, case

USB_C_METAL = (8.28, 2.43)  # USB Type-C R2.5 Fig 3-3, maximum metal plug envelope
USB_C_OVERMOLD = (12.85, 7.0)  # maximum straight cable body, stays outside the wall
MIN_WEB = 1.0  # wall left between neighbouring openings
PIN_TOOL = 1.0  # straightened paper clip through the nRPIBOOT pinhole
MIN_CORNER_FLAT = 0.9  # flat wall between an opening's edge round and a corner radius


class Report:
    def __init__(self) -> None:
        self.lines: list[str] = []
        self.failures: list[str] = []

    def check(self, condition: bool, msg: str) -> None:
        self.lines.append(f"  {'ok  ' if condition else 'FAIL'}  {msg}")
        if not condition:
            self.failures.append(msg)


def _overlap(a: Shape, b: Shape) -> float:
    intersection = a & b
    return sum(solid.volume for solid in intersection.solids()) if intersection is not None else 0.0


def _near(a: BoundBox, b: BoundBox, gap: float) -> bool:
    return not (a.max.X + gap < b.min.X or b.max.X + gap < a.min.X
                or a.max.Y + gap < b.min.Y or b.max.Y + gap < a.min.Y
                or a.max.Z + gap < b.min.Z or b.max.Z + gap < a.min.Z)  # fmt: skip


def nearby(solid: Shape, others: list[tuple[str, Shape]], gap: float) -> list[str]:
    """Names of the shapes closer than gap."""
    box = solid.bounding_box()
    return [
        name
        for name, other in others
        if _near(box, other.bounding_box(), gap) and solid.distance_to(other) < gap - 1e-6
    ]


def review(a: case.Assembly) -> Report:
    lay, p = a.lay, a.process
    r = Report()
    parts: list[tuple[str, Shape]] = list(lay.board.parts.items())
    lids = list(a.lids.items())

    for body in [a.base, a.cap, *(lid.part for _, lid in lids)]:
        r.check(
            body.is_valid and len(body.solids()) == 1,
            f"{body.label}: one valid solid, {body.volume / 1000:.2f} cm3",
        )
        r.check(_overlap(body, lay.board.body) < 0.001, f"{body.label} clears the PCB")
    hits = nearby(a.base, parts, 0.15)
    r.check(not hits, "base clears components and solder tails" + _names(hits))
    for foot in case.feet(lay):
        r.check(
            _overlap(foot, a.base) < 0.001
            and not nearby(foot, [("board", lay.board.body), *parts], 0.5)
            and all(_overlap(f.driver, foot) < 0.001 for f in lay.fasteners),
            f"foot at {foot.center().X:.0f}, {foot.center().Y:.0f} clears the base, PCB and screws",
        )
    _webs(r, lay)
    _corners(r, lay)
    r.check(
        all(_overlap(Pos(0, 0, dz) * lay.board.body, a.base) < 0.001 for dz in (0.2, 1, 3, 6)),
        "PCB lowers vertically onto its pegs",
    )
    _lights(r, lay, a)
    _fasteners(r, a, parts)
    _cap(r, a, parts)
    if lay.battery is not None:
        _battery(r, a, parts)

    floor = lay.top_out - p.mark_depth
    for name, lid in lids:
        _lid(r, a, name, lid, parts, floor)
    return r


def _names(hits: list[str]) -> str:
    return ": " + ", ".join(hits) if hits else ""


def _lights(r: Report, lay: case.Layout, a: case.Assembly) -> None:
    """Allow for board movement on the pegs as the lid passes the LEDs."""
    play = (case.HOLE_D - case.LOCATOR_D) / 2 + 0.05 + 0.20  # pegs, placement, print error
    w, d, _ = case.LIGHT_PACKAGE
    blocked = []
    for ref in case.LIGHTS:
        b = lay.board.box(ref)
        sweep = Pos(b.center().X, b.center().Y, lay.z_bottom) * Box(
            w + 2 * play, d + 2 * play, b.max.Z + 0.2 - lay.z_bottom, align=case.BASE
        )
        if any(_overlap(sweep, lid.part) > 0.001 for lid in a.lids.values()):
            blocked.append(ref)
    r.check(not blocked, "the shell passes all six LEDs during assembly" + _names(blocked))


def _fasteners(r: Report, a: case.Assembly, parts: list[tuple[str, Shape]]) -> None:
    lay = a.lay
    engagement = lay.fasteners[0].tip - lay.seat
    r.check(
        3 <= engagement <= case.SPACER_H - 1, f"each M3 screw engages {engagement:.2f} mm of spacer"
    )
    for f in lay.fasteners:
        spacer, screw = f.spacer(lay.seat), f.screw
        # The head recess can open sideways, but the screw still needs a bearing face.
        bearing = _overlap(Pos(0, 0, 0.02) * screw, a.base) / 0.02
        need = 7.0 if a.process.bridges else 12.0
        r.check(
            bearing >= need, f"screw head bears on {bearing:.1f} mm² of base at {f.x:g}, {f.y:g}"
        )
        socket = extrude(
            Pos(f.x, f.y, lay.seat + case.SPACER_H)
            * RegularPolygon(case.SOCKET_AF / 2, 6, major_radius=False),
            amount=2.0,
        )
        r.check(
            screw.bounding_box().min.Z > lay.z_bottom + 0.2
            and not nearby(spacer, parts, 0.15)
            and _overlap(a.base, spacer) + _overlap(a.base, screw) < 0.001
            and _overlap(lay.board.body, screw) < 0.001
            and all(
                _overlap(spacer, lid.part) + _overlap(screw, lid.part) < 0.001
                and screw.distance_to(lid.part) >= 0.2
                and f.driver.distance_to(lid.part) >= 0.2
                and spacer.distance_to(lid.part) < 0.001
                and (socket - lid.part).volume < 0.001
                for lid in a.lids.values()
            ),
            f"spacer seats in a blind socket and the screw clears at {f.x:g}, {f.y:g}",
        )


def _cap(r: Report, a: case.Assembly, parts: list[tuple[str, Shape]]) -> None:
    lay, cap = a.lay, a.cap
    switch = lay.board.parts[case.BUTTON]
    centre = lay.board.box(case.BUTTON).center()
    turned = Pos(centre.X, centre.Y) * Rot(Z=25) * Pos(-centre.X, -centre.Y)
    r.check(
        all(_overlap(Pos(0, 0, z) * turned * cap, switch) > 0.01 for z in (0, case.CAP_LIFT)),
        "square skirt stops the button turning through 25 degrees",
    )
    r.check(cap.distance_to(switch) < 0.001 and _overlap(cap, switch) < 0.001,
            "button rests on the actuator")  # fmt: skip
    fixed = [
        (case.BUTTON, s)
        for s in switch.solids()
        if s.bounding_box().max.Z < switch.bounding_box().max.Z - 0.1
    ]
    other = [(ref, part) for ref, part in parts if ref != case.BUTTON]
    for dz in (0, -case.BUTTON_TRAVEL):
        hits = nearby(Pos(0, 0, dz) * cap, [*fixed, *other], 0.1)
        r.check(not hits, f"button clears the switch housing and components at {dz:g} mm"
                + _names(hits))  # fmt: skip


def _lid(
    r: Report,
    a: case.Assembly,
    name: str,
    lid: case.Lid,
    parts: list[tuple[str, Shape]],
    floor: float,
) -> None:
    lay, p, part = a.lay, a.process, lid.part
    web = case.TOP - p.mark_depth
    backing = Compound(
        [
            extrude(Pos(0, 0, lay.top_inside + 0.01) * s, amount=web - 0.02)
            for s in case._artwork(lay, p)
        ]
    )
    r.check(
        _overlap(part, lid.markings) < 0.001
        and len((part + lid.markings).solids()) == 1
        and (backing - part).volume < 0.001
        and abs(part.bounding_box().max.Z - lay.top_out) < 0.001,
        f"{name}: markings fill {p.mark_depth:g} mm pockets flush with {web:g} mm beneath",
    )
    # The lid's bounds hold every part, so measure each part once.
    gaps = {ref: part.distance_to(s) for ref, s in parts}
    hits = [ref for ref, gap in gaps.items() if gap < 0.15]
    r.check(
        not hits and _overlap(part, a.base) < 0.001,
        f"{name} clears the base and components" + _names(hits),
    )
    outside = case._outline(lay).face().outer_wire()
    ring = Face(outside.offset_2d(-0.3)) - Face(outside.offset_2d(-0.7))
    skirt = extrude(Pos(0, 0, lay.z_bottom + 0.02) * ring.face(), amount=case.FLOOR + 0.8)
    r.check((skirt - part).volume < 0.001, f"{name} forms the whole outside wall")
    r.check(
        all(_overlap(Pos(0, 0, dz) * part, a.base) < 0.001 for dz in (0.2, 1, 3, 6, 10))
        and all(
            _overlap(Pos(0, 0, dz) * part, lay.board.parts[ref]) < 0.001
            for ref, (kind, _) in lay.ports.items()
            if kind == "rj45"
            for dz in (0.5, 1, 3, 6, 12)
        ),
        f"{name} lifts straight off the base and board",
    )
    r.check(
        part.distance_to(a.base) >= p.base_gap - 1e-5,
        f"{name} leaves the base {p.base_gap:g} mm each side",
    )
    _stop(r, lay, name, part, [(ref, s) for ref, s in parts if gaps[ref] < case.PCB_FLOAT + 0.05])
    free = p.cap_gap - 0.05
    r.check(
        all(
            _overlap(Pos(dx, dy, dz) * a.cap, part) < 0.001
            for dx, dy in ((-free, 0), (free, 0), (0, -free), (0, free))
            for dz in (-case.BUTTON_TRAVEL, 0, 0.1)
        )
        and _overlap(Pos(p.cap_gap + 0.05, 0, 0) * a.cap, part) > 0.001
        and _overlap(Pos(0, 0, case.CAP_LIFT - 0.01) * a.cap, part) < 0.001
        and _overlap(Pos(0, 0, case.CAP_LIFT + 0.05) * a.cap, part) > 0.001,
        f"{name} retains the button and clears its offset stroke",
    )
    for o in lay.openings:
        _access(r, lay, name, o, part, a.base)
    _usb_lift(r, lay, name, part)
    _top(r, lay, name, part, floor)
    if lid.module is not None:
        _oled(r, a, name, lid, parts)


def _stop(
    r: Report, lay: case.Layout, name: str, part: Shape, close: list[tuple[str, Shape]]
) -> None:
    """Without spacers, the peg posts stop the board PCB_FLOAT above its working height."""
    rise = case.PCB_FLOAT
    top = extrude(
        Pos(0, 0, lay.seat - 0.1) * Face(lay.board.outline().outer_wire()),
        amount=0.1,
        dir=(0, 0, 1),
    )
    r.check(
        _overlap(Pos(0, 0, rise - 0.02) * top, part) < 0.001
        and all(_overlap(Pos(0, 0, rise - 0.02) * s, part) < 0.001 for _, s in close)
        and _overlap(Pos(0, 0, rise + 0.02) * top, part) > 0.001,
        f"{name}: the peg posts stop the board {rise:g} mm above its working height",
    )
    tip = lay.seat + rise + case.LOCATOR_TIP
    r.check(
        all(
            _overlap(Pos(h.X, h.Y, tip) * Cylinder(case.LOCATOR_D / 2, 0.9, align=case.BASE), part)
            < 0.001
            for h in lay.pegs
        ),
        f"{name}: peg tips stop short of the socket ends",
    )


def _access(
    r: Report, lay: case.Layout, name: str, o: case.Opening, lid: Shape, base: Shape
) -> None:
    if o.kind == "usb-c":
        # The plug shell has round ends (USB Type-C Fig. 3-3). A 1 mm corner encloses them.
        profile = RectangleRounded(USB_C_METAL[0] + 1, USB_C_METAL[1] + 0.8, 1.0)
        shoulder = case.MATED_SHOULDER[o.ref]
        gap = shoulder - abs(o.y_wall - o.y_face)
        paths = [
            extrude(o.plane(o.y_face) * profile, amount=12),
            extrude(
                o.plane(o.y_face - o.inward * shoulder) * Rectangle(*USB_C_OVERMOLD), amount=12
            ),
        ]
        detail = f"; {gap:.3f} mm shoulder clearance"
    elif o.kind == "rj45":
        face = Rectangle(o.width - 2 * case.PORT_FIT, o.height - 2 * case.PORT_FIT)
        paths, gap, detail = [extrude(o.plane(o.y_face) * face, amount=10)], 1.0, ""
    else:
        paths = [extrude(o.plane(o.y_face) * Circle(PIN_TOOL / 2), amount=10)]
        gap, detail = 1.0, ""
    r.check(
        gap >= case.SHOULDER_GAP
        and all(_overlap(path, s) < 0.001 for path in paths for s in (lid, base)),
        f"{name} {o.label} reachable from outside{detail}",
    )
    if o.kind != "usb-c":
        return
    # Beside and below the opening, the exterior stays on one plane.
    for z in (o.z, lay.z_bottom + 0.6):
        for side in (-1, 1):
            gauge = Pos(o.x + side * 6.1, o.y_wall + o.inward * 0.05, z) * Box(0.2, 0.1, 0.2)
            if abs(_overlap(lid, gauge) - gauge.volume) > 1e-5:
                r.check(False, f"{name} {o.label} port face is stepped")


def _usb_lift(r: Report, lay: case.Layout, name: str, shell: Shape) -> None:
    caught = []
    for o in lay.openings:
        if o.kind != "usb-c":
            continue
        # The wall below the opening passes the receptacle mouth when the shell lifts.
        travel = Pos(o.x, o.y_face + o.inward * 0.05, lay.z_bottom) * Box(
            o.width + 0.4, 0.5, o.z + o.height / 2 - lay.z_bottom, align=case.BASE
        )
        if _overlap(shell, travel) > 0.001:
            caught.append(o.label or o.ref)
    r.check(not caught, f"{name}: USB mouths clear the lifting shell" + _names(caught))


def _top(r: Report, lay: case.Layout, name: str, lid: Part, floor: float) -> None:
    mid = lay.top_inside + case.TOP / 2
    if lay.divider_x is None:
        pitch = (lay.length - 24 + 2) / 7
        r.check(
            all(
                not lid.is_inside((column * pitch, row, mid))
                for column in range(-3, 4)
                for row in (-38, -33, 12, 18, 24, 30, 36)
            ),
            f"{name}: seven open vents in each of the seven rows",
        )
    xs = (
        lay.control_left + 1,
        lay.display_x,
        lay.board.box(case.BUTTON).center().X,
        lay.length / 2 - 11,
    )
    r.check(
        all(
            not lid.is_inside((x, y, floor + 0.05)) and lid.is_inside((x, y, floor - 0.05))
            for y in (2, -21)
            for x in xs
        ),
        f"{name}: both lines run the length of the control row",
    )


def _oled(
    r: Report, a: case.Assembly, name: str, lid: case.Lid, parts: list[tuple[str, Shape]]
) -> None:
    lay, module = a.lay, lid.module
    assert module is not None
    ax, ay, width, height = case.OLED.active
    z = lay.top_inside - case.GLASS_GAP
    area = Pos(lay.display_x + ax, lay.display_y + ay, z) * Rectangle(width, height)
    sight = extrude(area, dir=(0, -1, 1), amount=(case.GLASS_GAP + case.TOP + 0.1) * 2**0.5)
    r.check(
        _overlap(lid.part, sight) < 1e-5, f"{name}: whole active area visible at 45° from the front"
    )
    hits = nearby(module, [*parts, ("button", a.cap)], 0.3)
    r.check(
        not hits and _overlap(lid.part, module) < 0.001,
        f"{name}: screen rests on its pads and clears the board and button" + _names(hits),
    )
    r.check(
        all(
            strip.distance_to(lid.part) < 0.001
            and strip.distance_to(module) < 0.001
            and _overlap(strip, lid.part) + _overlap(strip, module) < 0.001
            for strip in case.tape(lay)
        ),
        f"{name}: tape lands meet the glass and roof outside the active area",
    )


def _battery(r: Report, a: case.Assembly, parts: list[tuple[str, Shape]]) -> None:
    lay = a.lay
    b = lay.battery
    assert b is not None
    others = [(ref, part) for ref, part in parts if ref != "S:J104"]
    for name, shape in (("pack", b.pack), ("leads", b.lead), ("plug", b.plug)):
        hits = nearby(shape, others, case.MIN_GAP)
        r.check(
            _overlap(shape, a.base) < 1e-3
            and _overlap(shape, lay.board.body) < 1e-3
            and not hits
            and all(_overlap(shape, lid.part) < 1e-3 for lid in a.lids.values()),
            f"RTC battery {name} fits its space" + _names(hits),
        )
    clearance = lay.board.body.distance_to(b.pack)
    r.check(clearance >= case.MIN_GAP, f"RTC pack {clearance:.2f} mm below the PCB")
    box = (b.pocket + b.channel).bounding_box()
    web = Pos(box.center().X, box.center().Y, b.bottom - 0.999) * Box(
        box.size.X, box.size.Y, 0.998, align=case.BASE
    )
    r.check((web - a.base).volume < 1e-3, "RTC recess leaves 1 mm of floor")
    r.check(
        b.lead_length + 10 <= battery.LEAD_MIN,
        f"RTC lead route {b.lead_length:.1f} mm of {battery.LEAD_MIN:g} mm",
    )
    r.check(
        all(_overlap(Pos(0, 0, dz) * lay.board.body, b.pack) < 1e-3 for dz in (0, 1, 3, 6)),
        "boards lift clear of the seated RTC battery",
    )


def _webs(r: Report, lay: case.Layout) -> None:
    thin = []
    for a, b in combinations(sorted(lay.openings, key=lambda o: o.x), 2):
        overlap = (
            a.z - a.height / 2 <= b.z + b.height / 2 and b.z - b.height / 2 <= a.z + a.height / 2
        )
        web = (b.x - b.width / 2) - (a.x + a.width / 2)
        if a.front == b.front and overlap and web < MIN_WEB:
            thin.append(f"{a.ref}/{b.ref} {web:.2f} mm")
    r.check(not thin, f"openings leave {MIN_WEB} mm or more of wall between them" + _names(thin))


def _corners(r: Report, lay: case.Layout) -> None:
    flat = lay.length / 2 - lay.corner_r
    near = []
    for o in lay.openings:
        edge = abs(o.x) + o.width / 2 + (case.PORT_EDGE_R if o.kind == "usb-c" else 0.0)
        if flat - edge < MIN_CORNER_FLAT:
            near.append(f"{o.ref} {flat - edge:.2f} mm")
    r.check(
        not near,
        f"openings leave {MIN_CORNER_FLAT} mm or more of flat wall before the corners"
        + _names(near),
    )


def _run(cm5: bool, process: str) -> tuple[str, list[str], int]:
    lay = case.cm5_layout() if cm5 else case.mainboard_layout()
    report = review(case.assemble(lay, case.PROCESSES[process]))
    return f"{'CM5' if cm5 else 'Mainboard'} case, {process}", report.lines, len(report.failures)


def main() -> int:
    import argparse
    from concurrent.futures import ProcessPoolExecutor

    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cm5", action="store_true", help="check only the CM5 case")
    parser.add_argument("--mainboard", action="store_true", help="check only the mainboard case")
    parser.add_argument("--process", choices=case.PROCESSES, help="check only one process")
    args = parser.parse_args()
    boards = [b for b in (False, True) if not (args.cm5 or args.mainboard) or b == args.cm5]
    processes = [args.process] if args.process else list(case.PROCESSES)
    runs = [(b, p) for b in boards for p in processes]
    with ProcessPoolExecutor(len(runs)) as pool:
        results = list(pool.map(_run, *zip(*runs)))
    failed = 0
    for title, lines, failures in results:
        print(title)
        print("\n".join(lines))
        failed += failures
    if failed:
        print(f"{failed} checks failed")
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
