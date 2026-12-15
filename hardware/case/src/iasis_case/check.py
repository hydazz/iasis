"""Check case fit, cable access and assembly clearances against the populated PCB."""

from itertools import combinations

from build123d import (
    BoundBox,
    Box,
    Compound,
    Cylinder,
    Face,
    Pos,
    Rectangle,
    RectangleRounded,
    Rot,
    extrude,
)
from build123d.topology.shape_core import Shape

from . import battery, case

USB_C_METAL = (8.28, 2.43)  # USB Type-C R2.5 Fig 3-3, maximum metal plug envelope
USB_C_OVERMOLD = (12.85, 7.0)  # maximum straight cable body, stays outside the wall
MIN_WEB = 1.0  # wall left between neighbouring openings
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
    lay = a.lay
    r = Report()
    parts: list[tuple[str, Shape]] = list(lay.board.parts.items())
    lids = list(a.lids.items())

    for body in [a.base, a.cap, a.bracket, *(lid.part for _, lid in lids)]:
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
    # Only the standoffs should come within the clearance below the finished PCB.
    centres = [(f.x, f.y) for f in lay.fasteners] + [(h.X, h.Y) for h in lay.carrier_rests]
    pad = Cylinder(case.STANDOFF_D / 2, case.MIN_GAP, align=case.BASE)
    supports = Compound([Pos(x, y, lay.support_z - case.MIN_GAP) * pad for x, y in centres])
    underside = Pos(0, 0, lay.support_z - case.MIN_GAP) * lay.board.body
    r.check(
        _overlap(a.base - supports, underside) < 0.001,
        f"base leaves {case.MIN_GAP:g} mm below the PCB away from the standoffs",
    )
    _webs(r, lay)
    _corners(r, lay)
    r.check(
        all(_overlap(Pos(0, 0, dz) * lay.board.body, a.base) < 0.001 for dz in (0.2, 1, 3, 6)),
        "PCB lowers vertically onto the base",
    )
    _lights(r, a, parts)
    _fasteners(r, a)
    _cap(r, a, parts)
    if lay.battery is not None:
        _battery(r, a, parts)

    floor = lay.top_out - case.MARK_DEPTH
    for name, lid in lids:
        _lid(r, a, name, lid, parts, floor)
    return r


def _names(hits: list[str]) -> str:
    return ": " + ", ".join(hits) if hits else ""


def _lights(r: Report, a: case.Assembly, parts: list[tuple[str, Shape]]) -> None:
    lay, bracket = a.lay, a.bracket
    hits = nearby(bracket, parts, case.MIN_GAP)
    r.check(not hits, "LED bracket clears the populated board" + _names(hits))
    bounds = bracket.bounding_box()
    r.check(
        abs(bounds.min.Z - lay.seat - case.BRACKET_GAP) < 1e-5
        and abs(lay.top_inside - bounds.max.Z - case.BRACKET_GAP) < 1e-5,
        "LED bracket is captive between the PCB and roof",
    )
    w, d, h = case.LIGHT_PACKAGE
    blocked = []
    shaded = []
    for ref in case.LIGHTS:
        b = lay.board.box(ref)
        # The loose board can move in the cavity as the lid comes down.
        sweep = Pos(b.center().X, b.center().Y, lay.z_bottom) * Box(
            w + 2 * case.CLEARANCE,
            d + 2 * case.END_CLEARANCE,
            b.max.Z + 0.2 - lay.z_bottom,
            align=case.BASE,
        )
        if any(_overlap(sweep, lid.part) > 0.001 for lid in a.lids.values()):
            blocked.append(ref)
        # The maximum package enters from below and its whole face must see the wall.
        depth = b.center().Y + d / 2 - lay.y_front
        path = Pos(b.center().X, lay.y_front + depth / 2, lay.seat) * Box(
            w, depth, h, align=case.BASE
        )
        if bracket.distance_to(path) < case.MIN_GAP - 1e-6:
            shaded.append(ref)
    r.check(not blocked, "the shell passes all six LEDs during assembly" + _names(blocked))
    r.check(not shaded, "all six LED cups open toward the front wall" + _names(shaded))


def _fasteners(r: Report, a: case.Assembly) -> None:
    lay = a.lay
    reach = lay.fasteners[0].tip - lay.seat
    r.check(
        case.INSERT_L <= reach <= case.INSERT_HOLE_DEPTH - 0.5,
        f"each M3 screw reaches {reach:.2f} mm into its post, through the "
        f"{case.INSERT_L:g} mm insert and short of the hole end",
    )
    # Sample the bearing faces inside each mounting-hole courtyard.
    land = Cylinder(2.5, 0.04, align=case.BASE) - Cylinder(2.0, 0.04, align=case.BASE)
    rim = Cylinder(
        case.HEAD_CLEAR / 2 + case.HEAD_RIM, case.HEAD_RECESS, align=case.BASE
    ) - Cylinder(case.HEAD_CLEAR / 2, case.HEAD_RECESS, align=case.BASE)
    for f in lay.fasteners:
        upper = Pos(f.x, f.y, lay.seat) * land
        lower = Pos(f.x, f.y, lay.support_z - 0.04) * land
        r.check(
            (lower - a.base).volume < 0.001
            and all((upper - lid.part).volume < 0.001 for lid in a.lids.values()),
            f"board clamped between post and standoff at {f.x:g}, {f.y:g}",
        )
        wall = Pos(f.x, f.y, lay.z_bottom) * rim
        r.check(
            (wall - a.base).volume < 0.001,
            f"round counterbore retains the plate around the head at {f.x:g}, {f.y:g}",
        )
        screw = f.screw
        bearing = _overlap(Pos(0, 0, 0.02) * screw, a.base) / 0.02
        r.check(
            bearing >= 7.0, f"screw head bears on {bearing:.1f} mm² of base at {f.x:g}, {f.y:g}"
        )
        hole = Pos(f.x, f.y, lay.seat) * Cylinder(
            case.INSERT_HOLE_D / 2, case.INSERT_HOLE_DEPTH, align=case.BASE
        )
        # Check the narrowest section around the insert and the cap over its end.
        wall = Pos(f.x, f.y, lay.seat) * Cylinder(
            case.POST_TIP_D / 2, case.INSERT_HOLE_DEPTH + 1, align=case.BASE
        )
        r.check(
            screw.bounding_box().min.Z > lay.z_bottom + 0.2
            and _overlap(a.base, screw) < 0.001
            and _overlap(lay.board.body, screw) < 0.001
            and all(
                _overlap(hole, lid.part) < 0.001
                and (wall - hole - lid.part).volume < 0.001
                and screw.distance_to(lid.part) >= 0.2
                and f.driver.distance_to(lid.part) >= 0.2
                for lid in a.lids.values()
            ),
            f"insert hole is blind in solid post and the screw clears at {f.x:g}, {f.y:g}",
        )


def _cap(r: Report, a: case.Assembly, parts: list[tuple[str, Shape]]) -> None:
    lay, cap = a.lay, a.cap
    switch = lay.board.parts[case.BUTTON]
    centre = lay.board.box(case.BUTTON).center()
    turns = [
        Pos(centre.X, centre.Y) * Rot(Z=angle) * Pos(-centre.X, -centre.Y) for angle in (-4, 4)
    ]
    r.check(
        all(
            _overlap(Pos(0, 0, z) * turn * cap, switch) > 0.001
            for turn in turns
            for z in (-case.BUTTON_TRAVEL, 0, case.CAP_LIFT)
        ),
        "square skirt stops rotation within four degrees in either direction",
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
    lay, part = a.lay, lid.part
    web = case.TOP - case.MARK_DEPTH
    backing = Compound(
        [
            extrude(Pos(0, 0, lay.top_inside + 0.01) * s, amount=web - 0.02)
            for s in case._artwork(lay)
        ]
    )
    r.check(
        _overlap(part, lid.markings) < 0.001
        and len((part + lid.markings).solids()) == 1
        and (backing - part).volume < 0.001
        and abs(part.bounding_box().max.Z - lay.top_out) < 0.001,
        f"{name}: markings fill {case.MARK_DEPTH:g} mm pockets flush with {web:g} mm beneath",
    )
    # The lid's bounds hold every part, so measure each part once. The posts' bearing edges
    # lie in the board-top plane, tangent to the parts' base fillets, where OCC's Linux x86
    # build reports contact that isn't there. Lift each part 1 µm off that plane.
    lift = Pos(0, 0, 0.001)
    gaps = {ref: part.distance_to(lift * s) for ref, s in parts}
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
        abs(part.distance_to(a.base) - case.BASE_GAP) < 1e-5,
        f"{name} leaves the base {case.BASE_GAP:g} mm each side",
    )
    # Measure travel along each axis, since the posts taper toward the board.
    stops = (
        Pos(-case.TAB_GAP, 0),
        Pos(case.TAB_GAP, 0),
        Pos(0, -case.BRACKET_GAP),
        Pos(0, case.BRACKET_GAP),
    )
    r.check(
        part.distance_to(a.bracket) > 0
        and all(
            part.distance_to(moved) < 1e-5 and _overlap(part, moved) < 0.001
            for moved in (offset * a.bracket for offset in stops)
        ),
        f"{name}: the front wall and posts retain the LED bracket",
    )
    free = case.CAP_GAP - 0.05
    r.check(
        all(
            _overlap(Pos(dx, dy, dz) * a.cap, part) < 0.001
            for dx, dy in ((-free, 0), (free, 0), (0, -free), (0, free))
            for dz in (-case.BUTTON_TRAVEL, 0, 0.1)
        )
        and _overlap(Pos(case.CAP_GAP + 0.05, 0, 0) * a.cap, part) > 0.001
        and _overlap(Pos(0, 0, case.CAP_LIFT - 0.01) * a.cap, part) < 0.001
        and _overlap(Pos(0, 0, case.CAP_LIFT + 0.05) * a.cap, part) > 0.001,
        f"{name} retains the button and clears its offset stroke",
    )
    for o in lay.openings:
        _access(r, a, name, o, part)
    _usb_lift(r, lay, name, part)
    _top(r, lay, name, lid, floor)
    if name == "oled":
        _oled(r, a, name, lid, parts)


def _access(r: Report, a: case.Assembly, name: str, o: case.Opening, lid: Shape) -> None:
    obstacles = (lid, a.base, a.bracket)
    if o.kind == "rj45":
        face = Rectangle(o.width - 2 * case.PORT_FIT, o.height - 2 * case.PORT_FIT)
        path = extrude(o.plane(o.y_face) * face, amount=10)
        r.check(
            all(_overlap(path, s) < 0.001 for s in obstacles),
            f"{name} {o.label} reachable from outside",
        )
        return
    # The plug shell has round ends (USB Type-C Fig. 3-3). A 1 mm corner encloses them.
    profile = RectangleRounded(USB_C_METAL[0] + 1, USB_C_METAL[1] + 0.8, 1.0)
    shoulder = case.MATED_SHOULDER[o.ref]
    gap = shoulder - abs(o.y_wall - o.y_face)
    paths = [
        extrude(o.plane(o.y_face) * profile, amount=12),
        extrude(o.plane(o.y_face - o.inward * shoulder) * Rectangle(*USB_C_OVERMOLD), amount=12),
    ]
    r.check(
        gap >= case.SHOULDER_GAP
        and all(_overlap(path, s) < 0.001 for path in paths for s in obstacles),
        f"{name} {o.label} reachable from outside; {gap:.3f} mm shoulder clearance",
    )
    # Beside and below the opening, the exterior stays on one plane.
    for z in (o.z, a.lay.z_bottom + 0.6):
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


def _top(r: Report, lay: case.Layout, name: str, lid: case.Lid, floor: float) -> None:
    mid = lay.top_inside + case.TOP / 2
    if lay.divider_x is None:
        pitch = (lay.length - 24 + 2) / 7
        r.check(
            all(
                not lid.part.is_inside((column * pitch, row, mid))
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
            not lid.part.is_inside((x, y, floor + 0.05))
            and not lid.markings.is_inside((x, y, floor + 0.05))
            and lid.part.is_inside((x, y, floor - 0.05))
            for y in (2, -21)
            for x in xs
        ),
        f"{name}: both lines stay recessed across the control row",
    )


def _oled(
    r: Report, a: case.Assembly, name: str, lid: case.Lid, parts: list[tuple[str, Shape]]
) -> None:
    lay, module = a.lay, a.lay.display.module
    area = lay.display.active
    sight = extrude(area, dir=(0, -1, 1), amount=(lay.top_out - area.center().Z + 0.1) * 2**0.5)
    r.check(
        _overlap(lid.part, sight) < 1e-5, f"{name}: whole active area visible at 45° from the front"
    )
    hits = nearby(module, [*parts, ("button", a.cap)], 0.3)
    r.check(
        not hits and _overlap(lid.part, module) < 0.001,
        f"{name}: screen rests on its pads and clears the board and button" + _names(hits),
    )
    r.check(
        all(_overlap(Pos(0, 0, -dz) * module, lid.part) < 0.001 for dz in (0.5, 1.0, 2.0))
        and all(
            lid.part.is_inside((lay.display_x + dx, lay.display_y + dy, lay.display_face - 0.5))
            for dx, dy in case.OLED.locators
        ),
        f"{name}: screen drops over both locating pegs",
    )
    pins = case.display_pins(lay)
    hits = nearby(Compound(pins), [*parts, ("button", a.cap)], case.MIN_GAP)
    r.check(
        len(pins) == 2
        and not hits
        and all(
            pin.is_valid
            and len(pin.solids()) == 1
            and _overlap(pin, module) < 0.001
            and _overlap(pin, Pos(0, 0, -0.1) * module) > 0.6
            and all(_overlap(Pos(0, 0, -dz) * pin, lid.part) < 0.001 for dz in (0, 1, 2, 3))
            for pin in pins
        ),
        f"{name}: both pins seat against the OLED PCB and clear the mainboard" + _names(hits),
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


def _run(cm5: bool) -> tuple[str, list[str], int]:
    lay = case.cm5_layout() if cm5 else case.mainboard_layout()
    report = review(case.assemble(lay))
    return f"{'CM5' if cm5 else 'Mainboard'} case", report.lines, len(report.failures)


def main() -> int:
    import argparse
    from concurrent.futures import ProcessPoolExecutor

    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cm5", action="store_true", help="check only the CM5 case")
    parser.add_argument("--mainboard", action="store_true", help="check only the mainboard case")
    args = parser.parse_args()
    boards = [b for b in (False, True) if not (args.cm5 or args.mainboard) or b == args.cm5]
    with ProcessPoolExecutor(len(boards)) as pool:
        results = list(pool.map(_run, boards))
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
