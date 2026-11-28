"""Build the tray, lids and button from the KiCad board outline and component positions.

Dimensions are in mm. Both lids split through the USB sockets and share a tray."""

import math
from dataclasses import dataclass, field
from functools import cached_property
from pathlib import Path
from typing import cast

from build123d import (
    Align,
    Axis,
    BoundBox,
    Box,
    Circle,
    Compound,
    Cone,
    Cylinder,
    Face,
    GeomType,
    Kind,
    Part,
    Plane,
    Pos,
    Rectangle,
    RectangleRounded,
    Rot,
    Sketch,
    SlotOverall,
    Text,
    Vector,
    chamfer,
    extrude,
    fillet,
)

from . import retention
from .artwork import icon
from .battery import Battery
from .battery import seat as battery_seat
from .board import Board, load
from .retention import DisplayMount, Fastener
from .side import Pair, pair
from .side import assemble as side_board

CLEARANCE = 0.3  # board edge to inner wall
PORT_FACE = 1.8  # board edge to outer wall at the plug shoulder
PORT_FIT = 0.30  # each side of the metal shell
SHOULDER_GAP = 0.05  # minimum fully seated plug shoulder to exterior wall
HEADROOM = 1.2  # clearance above the tallest part
MIN_GAP = 0.3  # smallest gap between the case and a part

WALL = 1.2
TOP = 1.6
FLOOR = 2.0
FLOOR_DEPTH = 3.0  # tray floor below the board STEP origin
TOP_CHAMFER = 0.8  # 45 degrees, supported when the cover prints top down
BASE_CHAMFER = 0.6
PORT_EDGE_R = 0.5  # outer edge of each USB-C opening
FOOT_D, FOOT_H = 8.0, 3.0  # adhesive bumper envelope

HOLE_D = 3.2  # M3 board mounting hole
PCB_T = 1.6  # Rev A measures 1.61 mm including finish
PCB_FLOAT = 0.2  # one layer of clearance above the board keeps the seam closed
# The pegs align the halves. The screws supply the clamping force.
LOCATOR_D, LOCATOR_INSERT = 2.8, 1.6
LOCATOR_TAPER = 0.4
LOCATOR_CLEARANCE = 0.4  # diametral allowance for printed socket shrinkage
LOCATOR_END_GAP = 1.2  # blind socket extends beyond the seated peg tip
LOCATOR_RELIEF = 0.4  # the plain socket locates the shell without bearing on the board
PILLAR_D = 6.6  # inside the mounting holes' 7 mm courtyard
STANDOFF_D = 7.0

PORTS = {
    "J401": ("usb-c", "1"),
    "J501": ("usb-c", "2"),
    "J601": ("usb-c", "3"),
    "J701": ("usb-c", "4"),
    "J801": ("usb-c", "5"),
    "J901": ("usb-c", "HOST"),
    "J1001": ("usb-c", "POWER"),
}

SIDE_PORTS = {
    "S:J401": ("usb-c", "ACCESSORY"),
    "S:J501": ("usb-c", "SERVICE"),
    "S:J601": ("rj45", "ETHERNET"),
    "S:SW501": ("pin", "RPIBOOT"),
}
PIN_D = 1.6

# A seated Apple 240 W plug left 0.60 mm at the 1.32 mm GCT USB4105 recess.
# Use that measured gap for the 1.08 mm Molex 105450 recess too.
GCT = ("J1001", "S:J501")
MATED_SHOULDER = {
    ref: 1.92 if ref in GCT else 1.68
    for ref, (kind, _) in (PORTS | SIDE_PORTS).items()
    if kind == "usb-c"
}

LIGHTS = ("D1170", "D1171", "D1172", "D1173", "D1174", "D1175")  # status, targets
LIGHT_PACKAGE = (4.1, 1.7, 2.1)  # OPSCO SK6812SIDE-A-012 B/2, maximum
BUTTON = "SW1171"
BUTTON_D, BUTTON_FIT = 10.0, 0.10  # radial fit in the cover
BUTTON_BORE_R = BUTTON_D / 2 + BUTTON_FIT
BUTTON_RING_W = 0.7  # one continuous line on the bed-facing layer
BUTTON_GUIDE_D = 14.0
BUTTON_FLANGE_D, BUTTON_FLANGE_H = 12.0, 1.2  # 45 degree top, so it prints either way up
# Cap lift must exceed board float so the roof cannot preload the switch.
BUTTON_LIFT, BUTTON_PROUD = 0.5, 0.2
BUTTON_ACTUATOR_D = 4.0  # switch region allowed to move under the cap
BUTTON_TRAVEL = 0.6  # swept volume for the case fit check


@dataclass(frozen=True)
class Display:
    """Module dimensions relative to the PCB centre, with the flex toward the front."""

    name: str
    pcb: tuple[float, float, float]  # x, y, thickness
    glass: tuple[float, float, float, float, float]  # centre X/Y, width, height, thickness
    active: tuple[float, float, float, float]  # active centre X/Y, width, height
    back: float  # tallest part under the PCB, connector included
    holes: tuple[tuple[float, float], ...]


# Dimensions from the Adafruit 938 board, fabrication drawing and STEP model.
OLED = Display(
    name="Adafruit 938 1.3in 128x64 OLED",
    pcb=(35.56, 33.02, 1.57),
    glass=(0.0, 0.06, 34.5, 23.0, 1.5),
    active=(0.0, 2.11, 29.42, 14.70),
    back=3.0,  # the JST-SH sockets
    holes=tuple((sx * 15.24, sy * 13.97) for sx in (-1, 1) for sy in (-1, 1)),
)
DISPLAY_OVER = ("J501", "J601")  # centred between ports 2 and 3
WINDOW_MARGIN = 0.5  # window beyond the active area, each side
WINDOW_BEVEL = 1.4  # 45 degree chamfer round the window's outer edge
GLASS_GAP = 0.4  # roof clearance for the tape over the flex
DISPLAY_HOLE_D = 2.5
DISPLAY_EAR_R = 2.54


COVERS = {"passive": None, "display": OLED}

SLOT_W = 2.6

TEXT_DEPTH = 0.2  # one layer of contrasting filament
WORDMARK = "iasis"
WORDMARK_SIZE = 8.0

BASE = (Align.CENTER, Align.CENTER, Align.MIN)
Z_UP = (0, 0, 1)  # the outline comes from the board's underside and faces down


@dataclass(frozen=True)
class Opening:
    """Wall opening centred at (x, z). y_face is the connector face and y_wall the outside wall."""

    ref: str
    kind: str  # usb-c, rj45 or pin
    label: str | None
    x: float
    z: float
    width: float
    height: float
    radius: float
    y_face: float
    y_wall: float

    @property
    def front(self) -> bool:
        return self.y_wall < 0

    @property
    def inward(self) -> int:
        """Sign of the inward Y direction."""
        return 1 if self.front else -1

    def plane(self, y: float) -> Plane:
        """Face the opening from outside, with X to the right and Y up."""
        return Plane(origin=(self.x, y, self.z), x_dir=(self.inward, 0, 0),
                     z_dir=(0, -self.inward, 0))  # fmt: skip

    def profile(self) -> Sketch:
        return RectangleRounded(self.width, self.height, self.radius)


@dataclass
class Layout:
    board: Board
    seat: float  # top surface the parts sit on
    cavity: Face  # cover inner outline, z = 0
    length: float  # outer
    width: float
    z_bottom: float  # tray underside
    corner_r: float  # outer corner radius including clearance and wall
    holes: list[Vector]
    parts_top: float  # excludes the RJ45 that passes through the roof
    split: float
    ports: dict[str, tuple[str, str]] = field(default_factory=lambda: dict(PORTS))
    battery: Battery | None = None

    @property
    def y_front(self) -> float:
        return -self.width / 2

    @property
    def y_rear(self) -> float:
        return self.width / 2

    @property
    def divider_x(self) -> float | None:
        return self.board.join_x if isinstance(self.board, Pair) else None

    @property
    def control_left(self) -> float:
        return self.divider_x + 6 if self.divider_x is not None else -self.length / 2 + 10

    @cached_property
    def openings(self) -> list[Opening]:
        return [_port(self, ref, kind, label) for ref, (kind, label) in self.ports.items()]

    @cached_property
    def display_x(self) -> float:
        return sum(self.board.box(ref).center().X for ref in DISPLAY_OVER) / len(DISPLAY_OVER)

    @cached_property
    def fasteners(self) -> tuple[Fastener, ...]:
        left, right = min(h.X for h in self.holes), max(h.X for h in self.holes)
        mounts = []
        for edge, angle in ((left, 0), (right, 180)):
            end = [h for h in self.holes if abs(h.X - edge) < 1]
            for h in (min(end, key=lambda h: h.Y), max(end, key=lambda h: h.Y)):
                mounts.append(Fastener(h.X, h.Y, self.z_bottom + retention.HEAD_RECESS, 12, angle))
        return tuple(mounts)

    def fastener_at(self, hole: Vector) -> Fastener | None:
        return next(
            (f for f in self.fasteners if math.hypot(f.x - hole.X, f.y - hole.Y) < 0.01), None
        )

    @property
    def support_z(self) -> float:
        """Support height that keeps the components at their STEP positions."""
        return self.seat - PCB_T

    @property
    def post_face(self) -> float:
        return self.seat + PCB_FLOAT

    @property
    def locator_face(self) -> float:
        return self.post_face + LOCATOR_RELIEF

    @cached_property
    def top_inside(self) -> float:
        """Both lids clear the screen and the tallest component."""
        top = self.parts_top + HEADROOM
        w, h, thickness = OLED.pcb
        boxes = [self.board.box(ref, exact=False) for ref in self.board.parts]
        local_top = max(
            [self.seat]
            + [
                b.max.Z
                for b in boxes
                if b.min.X < self.display_x + w / 2 + MIN_GAP
                and b.max.X > self.display_x - w / 2 - MIN_GAP
                and b.min.Y < h / 2 + MIN_GAP
                and b.max.Y > -h / 2 - MIN_GAP
            ]
        )
        top = max(top, local_top + MIN_GAP + OLED.back + thickness + OLED.glass[4] + GLASS_GAP)
        return math.ceil(top * 2) / 2

    @cached_property
    def button(self) -> Part:
        return _button(self)


@dataclass
class Cover:
    part: Part
    intrusions: dict[str, Part]  # solids that reach into the cavity, for the fit check
    display: Part | None  # the module's envelope
    markings: Compound
    fasteners: tuple[Fastener, ...]
    display_mount: DisplayMount | None


def layout(
    board: Board,
    ports: dict[str, tuple[str, str]] = PORTS,
) -> Layout:
    required = set(ports) | set(LIGHTS) | {BUTTON}
    missing = required - board.parts.keys()
    if missing:
        raise ValueError("board STEP lacks enclosure references: " + ", ".join(sorted(missing)))
    size = board.size
    radii = [e.radius for e in board.outline().edges() if e.geom_type == GeomType.CIRCLE]
    corner = min(radii, default=0.0)
    return Layout(
        board=board,
        # The component bases locate the finished top face. The STEP board body models the core.
        seat=min(board.box(ref).min.Z for ref in (*LIGHTS, BUTTON)),
        # Arc joins add zero-length arcs at the outline's tangent points, which mesh badly.
        cavity=Face(board.outline().outer_wire().offset_2d(CLEARANCE, kind=Kind.INTERSECTION)),
        length=size.X + 2 * (CLEARANCE + WALL),
        width=size.Y + 2 * PORT_FACE,
        z_bottom=-(FLOOR_DEPTH + FLOOR),
        corner_r=corner + CLEARANCE + min(WALL, PORT_FACE - CLEARANCE),
        holes=board.holes(HOLE_D),
        parts_top=max(
            board.box(ref, exact=False).max.Z
            for ref in board.parts
            if ports.get(ref, (None, None))[0] != "rj45"
        ),
        # The tray holds the LEDs whole, so only the tray passes them during assembly.
        split=max(board.box(ref).max.Z for ref in LIGHTS) + 0.4,
        ports=dict(ports),
    )


def _facing(lay: Layout, ref: str) -> tuple[BoundBox, float, float]:
    """Return the part bounds, its outward face Y and the matching wall Y."""
    bb = lay.board.box(ref)
    if bb.center().Y > 0:
        return bb, bb.max.Y, lay.y_rear
    return bb, bb.min.Y, lay.y_front


def _mouth_y(board: Board, ref: str) -> float:
    bb = board.box(ref)
    return bb.max.Y if bb.center().Y > 0 else bb.min.Y


def _nose(board: Board, ref: str) -> BoundBox:
    bb = board.box(ref)
    y_face = _mouth_y(board, ref)
    inward = -1 if y_face > 0 else 1
    # The nose section excludes shell anchors and solder tails from the opening.
    section = board.parts[ref] & (
        Pos(bb.center().X, y_face + inward * 0.05, bb.center().Z)
        * Box(bb.size.X + 2, 0.10, bb.size.Z + 2)
    )
    return section.bounding_box()


def _port(lay: Layout, ref: str, kind: str, label: str) -> Opening:
    _, y_face, y_wall = _facing(lay, ref)
    nose = _nose(lay.board, ref)
    if kind == "pin":  # centred on the actuator
        w = h = PIN_D
    else:
        w, h = nose.size.X + 2 * PORT_FIT, nose.size.Z + 2 * PORT_FIT
    corner = {"usb-c": 1.5, "rj45": 0.5}.get(kind, h / 2)  # pinholes are round
    return Opening(
        ref,
        kind,
        label,
        nose.center().X,
        nose.center().Z,
        w,
        h,
        min(h / 2 - 0.01, corner),
        y_face,
        y_wall,
    )


def _outline(lay: Layout) -> Sketch:
    return RectangleRounded(lay.length, lay.width, lay.corner_r)


def _foot_centres(lay: Layout) -> list[tuple[float, float]]:
    return [(x, y) for x in (-lay.length / 2 + 17, lay.length / 2 - 17) for y in (-42, 42)]


def foot() -> Part:
    """Clearance model for an adhesive foot."""
    body = Cylinder(FOOT_D / 2, FOOT_H, align=BASE)
    body.label = "adhesive rubber bumper envelope"
    return cast(Part, body)


def feet(lay: Layout) -> list[Part]:
    body = foot()
    return [Pos(x, y, lay.z_bottom - FOOT_H) * body for x, y in _foot_centres(lay)]


def tray(lay: Layout) -> Part:
    z0 = lay.z_bottom
    body = extrude(Pos(0, 0, z0) * _outline(lay), amount=lay.split - z0)
    body = chamfer(body.edges().group_by(Axis.Z)[0], BASE_CHAMFER)
    body -= extrude(Pos(0, 0, z0 + FLOOR) * lay.cavity, amount=lay.split - z0 - FLOOR + 1, dir=Z_UP)
    floor_top = z0 + FLOOR
    body += Compound(
        [
            Pos(h.X, h.Y, floor_top - 0.1)
            * Cylinder(STANDOFF_D / 2, lay.support_z - floor_top + 0.1, align=BASE)
            for h in lay.holes
        ]
    )
    taper_z = lay.locator_face + LOCATOR_INSERT - LOCATOR_TAPER
    pegs = [h for h in lay.holes if lay.fastener_at(h) is None]
    for h in pegs:
        peg = Pos(h.X, h.Y, lay.support_z - 0.1) * Cylinder(
            LOCATOR_D / 2, taper_z - lay.support_z + 0.1, align=BASE
        )
        peg += Pos(h.X, h.Y, taper_z) * Cone(
            LOCATOR_D / 2, LOCATOR_D / 2 - LOCATOR_TAPER, LOCATOR_TAPER, align=BASE
        )
        if h != pegs[0]:
            # Only the first peg fixes both axes. Flats on the others release hole-spacing error.
            delta = h - pegs[0]
            along = math.degrees(math.atan2(delta.Y, delta.X))
            peg &= (
                Pos(h.X, h.Y, lay.support_z - 0.1)
                * Rot(Z=along)
                * Box(
                    LOCATOR_D - 0.4,
                    LOCATOR_D + 1,
                    taper_z - lay.support_z + LOCATOR_TAPER + 1,
                    align=BASE,
                )
            )
        body += peg
    body -= Compound([_wall_cut(o) for o in lay.openings])
    for f in lay.fasteners:
        shoulder = f.bearing + 0.4
        body += Pos(f.x, f.y, z0 + FLOOR - 0.1) * Cylinder(
            4.2, shoulder - z0 - FLOOR + 0.1, align=BASE
        )
        body += Pos(f.x, f.y, shoulder) * Cone(
            4.2, STANDOFF_D / 2, 4.2 - STANDOFF_D / 2, align=BASE
        )
        body -= f.head_cut
    if lay.battery is not None:
        body -= lay.battery.pocket + lay.battery.channel
    body.label = "tray"
    # build123d's boolean annotations lose the result's dimensional subtype.
    return cast(Part, body)


def cover(lay: Layout, name: str, display: Display | None) -> Cover:
    top_in = lay.top_inside
    top_out = top_in + TOP
    z0 = lay.split

    shell = extrude(Pos(0, 0, z0) * _outline(lay),
                    amount=top_out - z0)  # fmt: skip
    shell = chamfer(shell.edges().group_by(Axis.Z)[-1], TOP_CHAMFER)
    shell -= extrude(Pos(0, 0, z0 - 1) * lay.cavity, amount=top_in - z0 + 1, dir=Z_UP)

    intrusions: dict[str, Part] = {}
    cuts: list[Part] = []
    # Clip edge pillars to the board outline so they clear the tray wall.
    board_edge = Face(lay.board.outline().outer_wire())
    edge = extrude(Pos(0, 0, lay.seat) * board_edge, amount=top_in - lay.seat + 1, dir=Z_UP)
    outside = extrude(Pos(0, 0, lay.seat) * _outline(lay), amount=top_in - lay.seat + 1)
    for i, h in enumerate(lay.holes):
        if (f := lay.fastener_at(h)) is not None:
            bottom = lay.post_face
            stem_top = 4.2
            shoulder = stem_top + (retention.BOSS_D - PILLAR_D) / 2
            pillar = (
                Pos(h.X, h.Y, bottom) * Cylinder(PILLAR_D / 2, stem_top - bottom, align=BASE)
            ) & edge
            pillar += Pos(h.X, h.Y, stem_top) * Cone(
                PILLAR_D / 2, retention.BOSS_D / 2, shoulder - stem_top, align=BASE
            )
            pillar += Pos(h.X, h.Y, shoulder) * Cylinder(
                retention.BOSS_D / 2, top_in + 0.5 - shoulder, align=BASE
            )
            pillar = cast(Part, pillar & outside) - f.receiver_cut
            cuts.append(f.receiver_cut)
        else:
            bottom = lay.locator_face
            pillar = Pos(h.X, h.Y, bottom) * Cylinder(
                PILLAR_D / 2, top_in - bottom + 0.5, align=BASE
            )
            pillar -= Pos(h.X, h.Y, bottom - 0.1) * Cylinder(
                (LOCATOR_D + LOCATOR_CLEARANCE) / 2,
                LOCATOR_INSERT + LOCATOR_END_GAP + 0.1,
                align=BASE,
            )
            pillar &= edge
        intrusions[f"pillar {i + 1}"] = cast(Part, pillar)
    switch = lay.board.box(BUTTON)
    sw = switch.center()
    # The flange's 45 degree top meets the bore edge BUTTON_FIT below its full height.
    guide_bottom = switch.max.Z + BUTTON_FLANGE_H - BUTTON_FIT + BUTTON_LIFT
    button_bore = Pos(sw.X, sw.Y, guide_bottom - 0.1) * Cylinder(
        BUTTON_BORE_R, top_out - guide_bottom + 1, align=BASE
    )
    guide = Pos(sw.X, sw.Y, guide_bottom) * Cylinder(
        BUTTON_GUIDE_D / 2, top_in - guide_bottom + 0.5, align=BASE
    )
    intrusions["button guide"] = cast(Part, guide - button_bore)
    cuts.append(button_bore)
    shell += Compound(list(intrusions.values()))

    cuts += [_wall_cut(o) for o in lay.openings]
    cuts += [extrude(Pos(0, 0, top_in - 1) * p, amount=TOP + 2) for p in _roof_openings(lay)]
    cuts += _top_slots(lay, top_in - 1, TOP + 2, display)
    cuts += _side_intakes(lay)
    cuts += _control_grooves(lay, top_out, display)

    display_part = None
    display_mount = None
    if display:
        face = top_in - GLASS_GAP - display.glass[4]
        display_mount = DisplayMount(lay.display_x, face, top_in, display.pcb[2], display.holes)
        window, display_part = _display(lay, display, top_in, top_out)
        cuts += [window, *display_mount.pilots]
        shell += Compound(display_mount.posts)
        intrusions |= {f"display post {i + 1}": p for i, p in enumerate(display_mount.posts)}

    markings = _markings(lay, top_out)
    shell -= Compound(cuts)
    shell -= markings
    shell.label = f"cover {name}"
    return Cover(
        part=cast(Part, shell),
        intrusions=intrusions,
        display=display_part,
        markings=markings,
        fasteners=lay.fasteners,
        display_mount=display_mount,
    )


def _display(lay: Layout, d: Display, top_in: float, top_out: float) -> tuple[Part, Part]:
    pw, pd, pt = d.pcb
    x = lay.display_x
    y = 0.0  # board centre, clear of the front pillars
    ax, ay, aw, ah = d.active
    w, h = aw + 2 * WINDOW_MARGIN, ah + 2 * WINDOW_MARGIN
    window = extrude(Pos(x + ax, y + ay, top_in - 1) * Rectangle(w, h), amount=TOP + 2)
    bevel = Pos(x + ax, y + ay, top_out - WINDOW_BEVEL) * Rectangle(w, h)
    window += extrude(bevel, amount=WINDOW_BEVEL + 1, taper=-45)

    gx, gy, gw, gh, gt = d.glass
    face = top_in - GLASS_GAP - gt  # the module PCB's top face
    # The front mounting ears are semicircular, with a notch between them.
    r = DISPLAY_EAR_R
    outline = RectangleRounded(pw, pd, r)
    outline -= Pos(0, -pd / 2 + r) * Rectangle(pw + 2, 2 * r)
    for hx in (-pw / 2 + r, pw / 2 - r):
        outline += Pos(hx, -pd / 2 + r) * Circle(r)
        outline += Pos(hx, -pd / 2 + 1.5 * r) * Rectangle(2 * r, r)
    module = extrude(Pos(x, y, face) * Sketch(outline.faces()), amount=-pt)
    for hx, hy in d.holes:
        module -= Pos(x + hx, y + hy, face - pt - 0.1) * Cylinder(
            DISPLAY_HOLE_D / 2, pt + 0.2, align=BASE
        )
    # Only the centre strip carries components. Keep the mounting ears clear.
    back = Pos(x, y, face - pt) * Box(
        pw, pd - 4 * r, d.back, align=(Align.CENTER, Align.CENTER, Align.MAX)
    )
    flex = Pos(x, -9, face - pt) * Box(
        22.2, 11.2, 0.3, align=(Align.CENTER, Align.CENTER, Align.MAX)
    )
    module += back + flex
    module += Pos(x + gx, y + gy, face) * Box(gw, gh, gt, align=BASE)
    module.label = f"{d.name} envelope"
    return window, cast(Part, module)


def _wall_cut(o: Opening) -> Part:
    start = o.plane(o.y_wall - o.inward)  # 1 mm outside
    cut = extrude(start * o.profile(), amount=-(WALL + 2))
    if o.kind != "usb-c":
        return cast(Part, cut)
    # Rounding the opening before splitting the wall gives both halves the same profile.
    w, h = o.width + 2 * PORT_EDGE_R + 2, o.height + 2 * PORT_EDGE_R + 2
    slab = extrude(o.plane(o.y_wall) * Rectangle(w, h), amount=-2 * PORT_EDGE_R) - cut
    lip = [
        e
        for e in slab.edges()
        if abs(e.bounding_box().min.Y - o.y_wall) < 1e-4
        and abs(e.bounding_box().max.Y - o.y_wall) < 1e-4
        and abs(e.center().X - o.x) < o.width / 2 + 1e-3
        and abs(e.center().Z - o.z) < o.height / 2 + 1e-3
    ]
    slab = fillet(lip, PORT_EDGE_R)
    block = extrude(start * Rectangle(w - 0.2, h - 0.2), amount=-(1 + 1.5 * PORT_EDGE_R))
    return cast(Part, cut + (block - slab))


def _artwork(lay: Layout) -> list[Sketch]:
    host, power, first = (lay.board.box(ref).center() for ref in ("J901", "J1001", "J401"))
    status = lay.board.box("D1170").center()
    sw = lay.board.box(BUTTON).center()
    ring = Sketch((Circle(BUTTON_BORE_R + BUTTON_RING_W) - Circle(BUTTON_BORE_R)).faces())
    marks = [
        Pos(host.X, lay.y_rear - 7) * icon("laptop-minimal"),
        Pos(power.X, lay.y_rear - 7) * icon("plug"),
        Pos(first.X, lay.y_front + 7) * Circle(1),
        Pos(status.X, lay.y_front + 7) * icon("activity", size=5.5),
        Pos(sw.X, sw.Y) * ring,
        Pos(lay.control_left + 15, sw.Y) * Text(WORDMARK, font_size=WORDMARK_SIZE),
    ]
    for ref, symbol in (("S:J401", "usb"), ("S:J501", "square-terminal")):
        if ref in lay.ports:
            marks.append(Pos(lay.board.box(ref).center().X, lay.y_rear - 7) * icon(symbol, size=8))
    return marks


def _markings(lay: Layout, top: float) -> Compound:
    marks = Compound([extrude(Pos(0, 0, top) * face, amount=-TEXT_DEPTH) for face in _artwork(lay)])
    marks.label = "markings"
    return marks


def _button(lay: Layout) -> Part:
    """The flange rests on the switch actuator."""
    sb = lay.board.box(BUTTON)
    sw = sb.center()
    flange_bottom = sb.max.Z
    flange_top = flange_bottom + BUTTON_FLANGE_H
    cap = Pos(sw.X, sw.Y, flange_top) * Cylinder(
        BUTTON_D / 2, lay.top_inside + TOP + BUTTON_PROUD - flange_top, align=BASE
    )
    flange = Pos(sw.X, sw.Y, flange_bottom) * Cylinder(
        BUTTON_FLANGE_D / 2, BUTTON_FLANGE_H, align=BASE
    )
    cap += chamfer(flange.edges().group_by(Axis.Z)[-1], (BUTTON_FLANGE_D - BUTTON_D) / 2)
    cap.label = "button"
    return cast(Part, cap)


def _roof_openings(lay: Layout) -> list[Sketch]:
    openings = []
    for ref, (kind, _) in lay.ports.items():
        if kind != "rj45":
            continue
        bb = lay.board.box(ref)
        front, rear = bb.min.Y - PORT_FIT, lay.y_rear + 1
        openings.append(
            Pos(bb.center().X, (front + rear) / 2)
            * Rectangle(bb.size.X + 2 * PORT_FIT, rear - front)
        )
    return openings


def _display_keepout(lay: Layout, display: Display) -> Sketch:
    return Pos(lay.display_x, 0) * Rectangle(display.pcb[0] + 4, display.pcb[1] + 4)


def _control_grooves(lay: Layout, top: float, display: Display | None) -> list[Part]:
    grooves = []
    left, right = lay.control_left, lay.length / 2 - 10
    for y in (2, -21):
        profile = Pos((left + right) / 2, y) * SlotOverall(right - left, 0.8)
        if display:
            profile = Sketch((profile - _display_keepout(lay, display)).faces())
        grooves.append(extrude(Pos(0, 0, top - 0.4) * profile, amount=0.6))
    if lay.divider_x is not None:
        profile = Pos(lay.divider_x, 0) * RectangleRounded(0.8, lay.width - 20, 0.39)
        grooves.append(extrude(Pos(0, 0, top - 0.4) * profile, amount=0.6))
    return grooves


def _side_intakes(lay: Layout) -> list[Part]:
    cuts = []
    for x in (-lay.length / 2, lay.length / 2):
        for y in (-24, 0, 24):
            plane = Plane(origin=(x - 2, y, 6), x_dir=(0, 1, 0), z_dir=(1, 0, 0))
            cuts.append(extrude(plane * SlotOverall(10, 2.8), amount=4))
    return cuts


def _top_slots(lay: Layout, z: float, depth: float, display: Display | None) -> list[Part]:
    avoid = [f.bounding_box() for f in _artwork(lay)]
    avoid += [p.bounding_box() for p in _roof_openings(lay)]
    bb = lay.board.box(BUTTON)
    avoid.append(
        (Pos(bb.center().X, bb.center().Y) * Circle(BUTTON_GUIDE_D / 2 + MIN_GAP)).bounding_box()
    )
    if display:
        avoid.append(_display_keepout(lay, display).bounding_box())
    slots = []
    rows = (12, 18, 24, 30, 36, -32, -37)
    left, right = -lay.length / 2 + 12, lay.length / 2 - 12
    zones = (
        [(left, right, rows)]
        if lay.divider_x is None
        else [
            (left, lay.divider_x - 5, range(-24, 25, 6)),
            (lay.divider_x + 5, right, rows),
        ]
    )
    for left, right, bands in zones:
        span = right - left
        count = math.ceil(span / 18)
        length = (span - 2 * (count - 1)) / count
        for y in bands:
            for i in range(count):
                x = left + length / 2 + i * (length + 2)
                profile = Pos(x, y, z) * SlotOverall(length, SLOT_W)
                b = profile.bounding_box()
                if any(
                    b.min.X < a.max.X + 2
                    and b.max.X > a.min.X - 2
                    and b.min.Y < a.max.Y + 2
                    and b.max.Y > a.min.Y - 2
                    for a in avoid
                ):
                    continue
                slots.append(extrude(profile, amount=depth))
    return slots


BOARDS = Path(__file__).resolve().parents[4] / "build" / "boards" / "iasis"
STEP = BOARDS / "board.step"  # the default population, which fits NoCM5 too


def assemble(
    *, cover_names: tuple[str, ...] = tuple(COVERS)
) -> tuple[Layout, Part, dict[str, Cover]]:
    lay = layout(load(STEP))
    covers = {name: cover(lay, name, COVERS[name]) for name in cover_names}
    return lay, tray(lay), covers


def assemble_cm5(
    *, cover_names: tuple[str, ...] = tuple(COVERS)
) -> tuple[Layout, Part, dict[str, Cover]]:
    main = load(STEP)
    both = pair(main, side_board(main))
    lay = layout(both, ports=PORTS | SIDE_PORTS)
    lay.battery = battery_seat(both, lay.z_bottom + FLOOR)
    covers = {name: cover(lay, name, COVERS[name]) for name in cover_names}
    return lay, tray(lay), covers


def main() -> None:
    import argparse

    from .viewer import show

    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cm5", action="store_true", help="show the CM5 case")
    args = parser.parse_args()
    show(*(assemble_cm5() if args.cm5 else assemble()))


if __name__ == "__main__":
    main()
