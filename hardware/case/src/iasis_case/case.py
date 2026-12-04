"""Build the base, lids and button from the KiCad board outline and component positions.

The lid forms the outer walls. Screws pass through the base and board into spacers
bonded to the lid. Dimensions are in mm in the board coordinate system."""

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
    FontStyle,
    GeomType,
    Part,
    Plane,
    Pos,
    Rectangle,
    RectangleRounded,
    RegularPolygon,
    Rot,
    Sketch,
    SlotCenterToCenter,
    SlotOverall,
    Text,
    Vector,
    chamfer,
    extrude,
    fillet,
)

from .artwork import icon
from .battery import Battery
from .battery import seat as battery_seat
from .board import Board, load
from .side import Pair, pair
from .side import assemble as side_board


@dataclass(frozen=True)
class Process:
    name: str
    mark_depth: float  # FDM fills the recess with a second colour; resin leaves it open
    cap_gap: float  # radial, button cap in the lid
    skirt_gap: float  # each side, button skirt on the switch housing
    base_gap: float  # each side, base plate inside the shell
    bridges: bool  # the screw bores bridge over the head recesses when the base prints floor down


# One 0.20 mm layer keeps the colour change on the face layer. The resin gaps allow
# ±0.2 mm on each SLA part.
FDM = Process("fdm", mark_depth=0.2, cap_gap=0.10, skirt_gap=0.35, base_gap=0.20, bridges=True)
RESIN = Process("resin", mark_depth=0.8, cap_gap=0.25, skirt_gap=0.50, base_gap=0.45, bridges=False)
PROCESSES = {p.name: p for p in (FDM, RESIN)}

CLEARANCE = 0.3  # board edge to the end walls
END_CLEARANCE = 0.5  # board edge to the port walls, which pass the USB mouths as the shell lifts
PORT_FACE = 1.8  # board edge to the port faces, set by the plug shoulders
PORT_FIT = 0.30  # each side of the metal shell
SHOULDER_GAP = 0.05  # minimum fully seated plug shoulder to exterior wall
HEADROOM = 1.2  # clearance above the tallest part
MIN_GAP = 0.3  # smallest gap between the case and a part

WALL = 1.2
TOP = 1.6
FLOOR = 2.0
FLOOR_DEPTH = 3.4  # base top to PCB underside; clears the foot heads
TOP_CHAMFER = 0.8  # 45 degrees, supported when the lid prints face down
BASE_CHAMFER = 0.6
SKIRT_CHAMFER = 0.2
PORT_EDGE_R = 0.5  # outer edge of each USB-C opening
RAIL_START, RAIL_REACH = 6.0, 2.6  # stiffens the port walls above the openings
FOOT_D, FOOT_H = 12.7, 1.5  # Heyco G2007 push-in bumper
FOOT_HOLE, FOOT_LAND, FOOT_HEAD_D = 4.0, 2.6, 6.4
FOOT_NECK_MAX, FOOT_HEAD_H = 2.8, 2.0

HOLE_D = 3.2  # M3 board mounting hole
PCB_T = 1.6  # Rev A measures 1.61 mm including finish
STANDOFF_D = 6.6  # inside the mounting holes' 7 mm courtyard
# The spacers set the board-to-lid height. Without them, the posts over the pegs stop the
# board 0.2 mm higher, so the base can't pass the shell's lower edge.
PCB_FLOAT = 0.2
POST_D = 6.6
LOCATOR_D, LOCATOR_TIP = 2.8, 2.2  # peg tip above the board
LOCATOR_TAPER = 0.4
LOCATOR_CLEARANCE = 1.0  # diametral; the post socket never locates the peg
LOCATOR_END_GAP = 1.2

SCREW_D, SCREW_L = 3.0, 8.0  # M3 × 8 ISO 7380-1 button head
SCREW_HEAD_D, SCREW_HEAD_H = 5.7, 1.65
SCREW_CLEAR, HEAD_CLEAR = 3.4, 6.4
HEAD_RECESS = 2.2  # head bearing face above the base underside
SPACER_H, SPACER_AF = 8.0, 5.5  # M3 female/female through-threaded hex, Würth 970080321
SOCKET_AF, SOCKET_DEPTH = 6.1, 4.0  # adhesive slip fit on the 5.5 mm hex
BOSS_AF = 9.2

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
CAP_D, CAP_FLANGE_D = 10.0, 15.0
CAP_LIFT, CAP_PROUD = 0.4, 0.2  # the flange meets the lid after CAP_LIFT
RING_R = 6.05  # outer edge of the ring round the button
SWITCH_WIDTH, SWITCH_BODY_H = 6.0, 3.8  # PTS645 fixed housing
SKIRT_DEPTH, SKIRT_WALL = 1.8, 1.3
BUTTON_TRAVEL = 0.6  # swept volume for the fit check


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
WINDOW_MARGIN = 0.5  # window beyond the active area, each side and rear
WINDOW_FRONT_MARGIN = 0.8  # shows the whole active area from 45 degrees in front
WINDOW_BEVEL = 1.4  # 45 degree chamfer round the window's outer edge
GLASS_GAP = 0.4  # roof clearance for the tape over the flex
DISPLAY_EAR_R = 2.54
DISPLAY_HOLE_D = 2.5
TAPE_W, TAPE_L, TAPE_X = 1.5, 17.0, 16.25  # on the glass's inactive side borders

LIDS = {"plain": None, "oled": OLED}

SLOT_W = 2.6
LINE_W = 0.8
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


@dataclass(frozen=True)
class Fastener:
    """A screw up through the base and board into a spacer bonded in the lid."""

    x: float
    y: float
    bearing: float  # head underside

    @property
    def tip(self) -> float:
        return self.bearing + SCREW_L

    @property
    def screw(self) -> Part:
        shank = Pos(self.x, self.y, self.bearing) * Cylinder(SCREW_D / 2, SCREW_L, align=BASE)
        head = Pos(self.x, self.y, self.bearing - SCREW_HEAD_H) * Cylinder(
            SCREW_HEAD_D / 2, SCREW_HEAD_H, align=BASE
        )
        return cast(Part, shank + head)

    def spacer(self, seat: float) -> Part:
        hexagon = RegularPolygon(SPACER_AF / 2, 6, major_radius=False)
        body = extrude(Pos(self.x, self.y, seat) * hexagon, amount=SPACER_H)
        body -= Pos(self.x, self.y, seat - 0.1) * Cylinder(SCREW_D / 2, SPACER_H + 0.2, align=BASE)
        return cast(Part, body)

    @property
    def driver(self) -> Part:
        return Pos(self.x, self.y, self.bearing - SCREW_HEAD_H - 30) * Cylinder(3, 30, align=BASE)


@dataclass
class Layout:
    board: Board
    seat: float  # top surface the parts sit on
    cavity: Face  # shell inner outline, z = 0
    length: float  # outer
    width: float
    z_bottom: float  # case underside
    corner_r: float  # outer corner radius including clearance and wall
    holes: list[Vector]
    parts_top: float  # excludes the RJ45 that passes through the roof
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

    @property
    def split(self) -> float:
        """Top of the base plate."""
        return self.z_bottom + FLOOR

    @property
    def support_z(self) -> float:
        """Support height that keeps the components at their STEP positions."""
        return self.seat - PCB_T

    @property
    def post_face(self) -> float:
        return self.seat + PCB_FLOAT

    @property
    def top_out(self) -> float:
        return self.top_inside + TOP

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
                and b.min.Y < self.display_y + h / 2 + MIN_GAP
                and b.max.Y > self.display_y - h / 2 - MIN_GAP
            ]
        )
        top = max(top, local_top + MIN_GAP + OLED.back + thickness + OLED.glass[4] + GLASS_GAP)
        return math.ceil(top * 2) / 2

    @cached_property
    def openings(self) -> list[Opening]:
        return [_port(self, ref, kind, label) for ref, (kind, label) in self.ports.items()]

    @cached_property
    def display_x(self) -> float:
        return sum(self.board.box(ref).center().X for ref in DISPLAY_OVER) / len(DISPLAY_OVER)

    @cached_property
    def display_y(self) -> float:
        """Puts the active area on the button's centreline."""
        return self.board.box(BUTTON).center().Y - OLED.active[1]

    @cached_property
    def fasteners(self) -> tuple[Fastener, ...]:
        """The outermost holes at each end."""
        left, right = min(h.X for h in self.holes), max(h.X for h in self.holes)
        mounts = []
        for edge in (left, right):
            end = [h for h in self.holes if abs(h.X - edge) < 1]
            for h in (min(end, key=lambda h: h.Y), max(end, key=lambda h: h.Y)):
                mounts.append(Fastener(h.X, h.Y, self.z_bottom + HEAD_RECESS))
        return tuple(mounts)

    def fastener_at(self, hole: Vector) -> Fastener | None:
        return next(
            (f for f in self.fasteners if math.hypot(f.x - hole.X, f.y - hole.Y) < 0.01), None
        )

    @property
    def pegs(self) -> list[Vector]:
        return [h for h in self.holes if self.fastener_at(h) is None]

    @property
    def hardware(self) -> list[Compound]:
        return [
            Compound([f.screw, f.spacer(self.seat)], label="M3 screw and spacer")
            for f in self.fasteners
        ]


@dataclass
class Lid:
    part: Part
    markings: Compound  # the recesses as solids; FDM prints them in a second colour
    module: Part | None  # the screen's envelope


@dataclass
class Assembly:
    lay: Layout
    process: Process
    base: Part
    lids: dict[str, Lid]
    cap: Part


def layout(board: Board, ports: dict[str, tuple[str, str]] = PORTS) -> Layout:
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
        cavity=RectangleRounded(size.X + 2 * CLEARANCE, size.Y + 2 * END_CLEARANCE, corner).face(),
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
        ports=dict(ports),
    )


def _facing(lay: Layout, ref: str) -> tuple[BoundBox, float, float]:
    """Return the part bounds, its outward face Y and the matching wall Y."""
    bb = lay.board.box(ref)
    if bb.center().Y > 0:
        return bb, bb.max.Y, lay.y_rear
    return bb, bb.min.Y, lay.y_front


def _nose(board: Board, ref: str) -> BoundBox:
    bb = board.box(ref)
    y_face = bb.max.Y if bb.center().Y > 0 else bb.min.Y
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
        ref, kind, label, nose.center().X, nose.center().Z, w, h, min(h / 2 - 0.01, corner),
        y_face, y_wall,
    )  # fmt: skip


def _outline(lay: Layout) -> Sketch:
    return RectangleRounded(lay.length, lay.width, lay.corner_r)


def _foot_centres(lay: Layout) -> list[tuple[float, float]]:
    return [(x, y) for x in (-lay.length / 2 + 18.5, lay.length / 2 - 18.5) for y in (-42, 42)]


def foot() -> Part:
    """Installed G2007 envelope with its maximum neck and insertion-head height."""
    body = Cylinder(FOOT_D / 2, FOOT_H, align=BASE)
    body += Pos(0, 0, FOOT_H) * Cylinder(FOOT_HOLE / 2, FOOT_NECK_MAX, align=BASE)
    body += Pos(0, 0, FOOT_H + FOOT_LAND) * Cylinder(
        FOOT_HEAD_D / 2, FOOT_NECK_MAX - FOOT_LAND + FOOT_HEAD_H, align=BASE
    )
    body.label = "push-in rubber foot"
    return cast(Part, body)


def feet(lay: Layout) -> list[Part]:
    body = foot()
    return [Pos(x, y, lay.z_bottom - FOOT_H) * body for x, y in _foot_centres(lay)]


def base(lay: Layout, process: Process) -> Part:
    """The plate inside the shell, carrying the board on standoffs and locating pegs."""
    z0 = lay.z_bottom
    floor_top = lay.split
    plate = Face(lay.cavity.outer_wire().offset_2d(-process.base_gap))
    body = extrude(Pos(0, 0, z0) * plate, amount=FLOOR)
    body = chamfer(body.edges().group_by(Axis.Z)[0], BASE_CHAMFER)
    # The standoffs and screw lands stay inside the board outline and the plate's sliding fit.
    height = lay.support_z - floor_top + 0.2
    board_area = extrude(
        Pos(0, 0, floor_top - 0.2) * Face(lay.board.outline().outer_wire()), amount=height, dir=Z_UP
    ) & extrude(Pos(0, 0, floor_top - 0.2) * plate, amount=height)
    supports = [
        Pos(h.X, h.Y, floor_top - 0.1)
        * Cylinder(STANDOFF_D / 2, lay.support_z - floor_top + 0.1, align=BASE)
        for h in lay.holes
    ]
    supports += [
        Pos(f.x, f.y, floor_top - 0.1)
        * Cylinder(4.5, f.bearing + 0.5 - floor_top + 0.1, align=BASE)
        for f in lay.fasteners
    ]
    body += Compound(supports) & board_area
    taper_z = lay.seat + LOCATOR_TIP - LOCATOR_TAPER
    pegs = lay.pegs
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
                * Box(LOCATOR_D - 0.4, LOCATOR_D + 1, taper_z - lay.support_z + 1, align=BASE)
            )
        body += peg
    for x, y in _foot_centres(lay):
        body += Pos(x, y, floor_top - 0.1) * Cylinder(4.1, FOOT_LAND - FLOOR + 0.1, align=BASE)
        body -= Pos(x, y, z0 - 0.1) * Cylinder(FOOT_HOLE / 2, FOOT_LAND + 0.2, align=BASE)
    for f in lay.fasteners:
        body -= _head_cut(lay, f, process.bridges)
    if lay.battery is not None:
        body -= lay.battery.pocket + lay.battery.channel
    body.label = "base"
    return cast(Part, body)


def _head_cut(lay: Layout, f: Fastener, bridges: bool) -> Part:
    """Screw bore with a head recess opening toward the nearest plate edge.

    With bridges, two layers close the recess before the round bore so it prints floor down."""
    side = math.copysign(1, f.x)
    end = math.copysign(1, f.y) if lay.width / 2 - abs(f.y) < 6 else 0
    angle = math.degrees(math.atan2(end, side))
    recess = Pos(f.x + 4 * side, f.y + 4 * end, lay.z_bottom - 0.1) * SlotCenterToCenter(
        math.hypot(8 * side, 8 * end), HEAD_CLEAR, rotation=angle
    )
    cut = extrude(recess, amount=f.bearing - lay.z_bottom + 0.1)
    if bridges:
        cut += Pos(f.x, f.y, f.bearing - 0.1) * Box(SCREW_CLEAR, HEAD_CLEAR, 0.3, align=BASE)
        cut += Pos(f.x, f.y, f.bearing - 0.1) * Box(SCREW_CLEAR, SCREW_CLEAR, 0.5, align=BASE)
    cut += Pos(f.x, f.y, f.bearing - 0.1) * Cylinder(
        SCREW_CLEAR / 2, lay.seat - f.bearing + 0.2, align=BASE
    )
    return cast(Part, cut)


def _shell(lay: Layout) -> Part:
    top_in, top_out = lay.top_inside, lay.top_out
    shell = extrude(Pos(0, 0, lay.z_bottom) * _outline(lay), amount=top_out - lay.z_bottom)
    shell = chamfer(shell.edges().group_by(Axis.Z)[-1], TOP_CHAMFER)
    shell = chamfer(shell.edges().group_by(Axis.Z)[0], SKIRT_CHAMFER)
    shell -= extrude(
        Pos(0, 0, lay.z_bottom - 1) * lay.cavity, amount=top_in - lay.z_bottom + 1, dir=Z_UP
    )
    # The thin lower port walls pass the receptacle mouths as the shell lifts. Above the
    # openings a rail stiffens each wall, short of the corner screws.
    for y_wall, inward in ((lay.y_front, 1), (lay.y_rear, -1)):
        shell += Pos(0, y_wall + inward * (RAIL_REACH + 0.8) / 2, RAIL_START) * Box(
            lay.length - 36, RAIL_REACH - 0.8, top_in - RAIL_START + 0.1, align=BASE
        )
    return cast(Part, shell)


def _posts(lay: Layout) -> Part:
    """Spacer bosses at the screws, and posts over the pegs that stop the board PCB_FLOAT above
    its seat."""
    top_in = lay.top_inside
    outside = extrude(Pos(0, 0, lay.seat) * _outline(lay), amount=top_in - lay.seat + 1)
    board_edge = extrude(
        Pos(0, 0, lay.seat) * Face(lay.board.outline().outer_wire()),
        amount=top_in - lay.seat + 1,
        dir=Z_UP,
    )
    socket = RegularPolygon(SOCKET_AF / 2, 6, major_radius=False)
    entry = lay.seat + SPACER_H - SOCKET_DEPTH
    posts = []
    for f in lay.fasteners:
        at = Pos(f.x, f.y, entry)
        boss = extrude(at * RegularPolygon(BOSS_AF / 2, 6, major_radius=False),
                       amount=top_in - entry + 0.1)  # fmt: skip
        boss = cast(Part, boss & outside)
        posts.append(boss - extrude(Pos(f.x, f.y, entry - 0.1) * socket, amount=SOCKET_DEPTH + 0.1))
    for h in lay.pegs:
        post = Pos(h.X, h.Y, lay.post_face) * Cylinder(
            POST_D / 2, top_in - lay.post_face + 0.1, align=BASE
        )
        depth = LOCATOR_TIP - PCB_FLOAT + LOCATOR_END_GAP
        post -= Pos(h.X, h.Y, lay.post_face - 0.1) * Cylinder(
            (LOCATOR_D + LOCATOR_CLEARANCE) / 2, depth + 0.1, align=BASE
        )
        posts.append(cast(Part, post & board_edge))
    return cast(Part, Compound(posts))


def lid(lay: Layout, display: Display | None, process: Process) -> Lid:
    top_in, top_out = lay.top_inside, lay.top_out
    shell = _shell(lay) + _posts(lay)
    cuts: list[Part] = [_wall_cut(o) for o in lay.openings if o.kind != "rj45"]
    # The Ethernet jack stands taller than the roof, so the lid opens over its footprint
    # from the bottom of its opening up.
    cuts += [
        extrude(Pos(0, 0, o.z - o.height / 2) * _jack_opening(lay, o.ref),
                amount=top_out - o.z + o.height / 2 + 1)
        for o in lay.openings
        if o.kind == "rj45"
    ]  # fmt: skip
    cuts += _top_slots(lay, top_in - 1, TOP + 2, display)
    cuts += _side_intakes(lay)
    sw = lay.board.box(BUTTON).center()
    cuts.append(Pos(sw.X, sw.Y, top_in - 1) * Cylinder(cap_hole(process) / 2, TOP + 2, align=BASE))
    module = None
    if display:
        window, module = _display(lay, display)
        shell += Compound(_oled_seats(lay))
        cuts.append(window)
    shell -= Compound(cuts)
    markings = _markings(lay, process)
    shell -= markings
    shell.label = "oled lid" if display else "lid"
    return Lid(cast(Part, shell), markings, module)


def cap_hole(process: Process) -> float:
    return CAP_D + 2 * process.cap_gap


def cap(lay: Layout, process: Process) -> Part:
    """The skirt guides the cap on the switch housing and the flange retains it under the lid."""
    sb = lay.board.box(BUTTON)
    c = sb.center()
    cone = (CAP_FLANGE_D - CAP_D) / 2
    cone_bottom = lay.top_inside - CAP_LIFT - (CAP_FLANGE_D - cap_hole(process)) / 2
    flange_bottom = cone_bottom - 1.0
    lower = sb.min.Z + SWITCH_BODY_H - SKIRT_DEPTH
    pocket = SWITCH_WIDTH + 2 * process.skirt_gap
    width = pocket + 2 * SKIRT_WALL
    body = Pos(c.X, c.Y, lower) * Box(width, width, flange_bottom - lower + 0.01, align=BASE)
    body -= Pos(c.X, c.Y, lower - 0.1) * Box(pocket, pocket, sb.max.Z - lower + 0.1, align=BASE)
    body += Pos(c.X, c.Y, flange_bottom - 0.01) * Cylinder(CAP_FLANGE_D / 2, 1.01, align=BASE)
    body += Pos(c.X, c.Y, cone_bottom) * extrude(Circle(CAP_FLANGE_D / 2), amount=cone, taper=45)
    body += Pos(c.X, c.Y, cone_bottom + cone - 0.01) * Cylinder(
        CAP_D / 2, lay.top_out + CAP_PROUD - cone_bottom - cone + 0.01, align=BASE
    )
    body.label = "button"
    return cast(Part, body)


def _oled_seats(lay: Layout) -> list[Part]:
    face = lay.top_inside - GLASS_GAP - OLED.glass[4]
    seats = []
    for i, (dx, dy) in enumerate(OLED.holes):
        x, y = lay.display_x + dx, lay.display_y + dy
        pad = Pos(x, y, face) * Cylinder(2.1, lay.top_inside - face + 0.1, align=BASE)
        # Two diagonal pins register the module while the tape bonds. The second
        # pin's flats release the hole-spacing tolerance along their common axis.
        if i in (0, 3):
            pin = Pos(x, y, face - 1.0) * Cylinder(0.9, 1.1, align=BASE)
            if i == 3:
                angle = math.degrees(math.atan2(dy, dx))
                pin &= Pos(x, y, face - 0.5) * Rot(Z=angle) * Box(1.2, 2, 1.2)
            pad += pin
        seats.append(cast(Part, pad))
    return seats


def tape(lay: Layout) -> list[Part]:
    return [
        Pos(lay.display_x + dx, lay.display_y, lay.top_inside - GLASS_GAP)
        * Box(TAPE_W, TAPE_L, GLASS_GAP, align=BASE)
        for dx in (-TAPE_X, TAPE_X)
    ]


def _display(lay: Layout, d: Display) -> tuple[Part, Part]:
    """Window and module envelope, including clear mounting corners."""
    top_in, top_out = lay.top_inside, lay.top_out
    pw, pd, pt = d.pcb
    x = lay.display_x
    ax, ay, aw, ah = d.active
    w, h = aw + 2 * WINDOW_MARGIN, ah + WINDOW_MARGIN + WINDOW_FRONT_MARGIN
    wy = ay + (WINDOW_MARGIN - WINDOW_FRONT_MARGIN) / 2
    window = extrude(Pos(x + ax, wy, top_in - 1) * Rectangle(w, h), amount=TOP + 2)
    bevel = Pos(x + ax, wy, top_out - WINDOW_BEVEL) * Rectangle(w, h)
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
    module = extrude(Pos(x, 0, face) * Sketch(outline.faces()), amount=-pt)
    for hx, hy in d.holes:
        module -= Pos(x + hx, hy, face - pt - 0.1) * Cylinder(
            DISPLAY_HOLE_D / 2, pt + 0.2, align=BASE
        )
    # Vendor components occupy the middle strip; the mounting-ear margins are bare.
    back = Pos(x, 0, face - pt) * Box(
        pw, pd - 4 * r, d.back, align=(Align.CENTER, Align.CENTER, Align.MAX)
    )
    flex = Pos(x, -9, face - pt) * Box(
        22.2, 11.2, 0.3, align=(Align.CENTER, Align.CENTER, Align.MAX)
    )
    module += back + flex
    module += Pos(x + gx, gy, face) * Box(gw, gh, gt, align=BASE)
    module.label = f"{d.name} envelope"
    return Pos(0, lay.display_y) * window, Pos(0, lay.display_y) * cast(Part, module)


def _wall_cut(o: Opening) -> Part:
    start = o.plane(o.y_wall - o.inward)  # 1 mm outside
    cut = extrude(start * o.profile(), amount=-(WALL + 2))
    if o.kind != "usb-c":
        return cast(Part, cut)
    # Round the opening's outer edge on a slab of wall.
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


def _artwork(lay: Layout, process: Process) -> list[Sketch]:
    """Marks for the ports, status light, button, name and the lines across the top."""
    host, power, first = (lay.board.box(ref).center() for ref in ("J901", "J1001", "J401"))
    status = lay.board.box("D1170").center()
    sw = lay.board.box(BUTTON).center()
    ring = Sketch((Circle(RING_R) - Circle(cap_hole(process) / 2)).faces())
    marks = [
        Pos(host.X, lay.y_rear - 7) * icon("laptop-minimal", stroke=0.9),
        Pos(power.X, lay.y_rear - 7) * icon("plug", stroke=0.9),
        Pos(first.X, lay.y_front + 7) * Circle(1),
        Pos(status.X, lay.y_front + 7) * icon("activity", size=5.5, stroke=0.85),
        Pos(sw.X, sw.Y) * ring,
        Pos(lay.control_left + 15, sw.Y)
        * Text(WORDMARK, font_size=WORDMARK_SIZE, font_style=FontStyle.BOLD),
    ]
    for ref, symbol in (("S:J401", "usb"), ("S:J501", "square-terminal")):
        if ref in lay.ports:
            marks.append(Pos(lay.board.box(ref).center().X, lay.y_rear - 7) * icon(symbol, size=8))
    return marks + _lines(lay)


def _lines(lay: Layout) -> list[Sketch]:
    """Two lines frame the control row, and the CM5 build marks the join between boards."""
    left, right = lay.control_left, lay.length / 2 - 10
    lines = []
    for y in (2, -21):
        lines.append(Pos((left + right) / 2, y) * SlotOverall(right - left, LINE_W))
    if lay.divider_x is not None:
        lines.append(Pos(lay.divider_x, 0) * RectangleRounded(LINE_W, lay.width - 20, 0.39))
    return lines


def _markings(lay: Layout, process: Process) -> Compound:
    top = lay.top_out
    marks = Compound(
        [
            extrude(Pos(0, 0, top) * face, amount=-process.mark_depth)
            for face in _artwork(lay, process)
        ]
    )
    marks.label = "markings"
    return marks


def _jack_opening(lay: Layout, ref: str) -> Sketch:
    """The Ethernet jack's footprint from its front to beyond the wall."""
    bb = lay.board.box(ref)
    front, rear = bb.min.Y - PORT_FIT, lay.y_rear + 1
    return Pos(bb.center().X, (front + rear) / 2) * Rectangle(
        bb.size.X + 2 * PORT_FIT, rear - front
    )


def _side_intakes(lay: Layout) -> list[Part]:
    cuts = []
    for x in (-lay.length / 2, lay.length / 2):
        for y in (-24, 0, 24):
            plane = Plane(origin=(x - 2, y, 6), x_dir=(0, 1, 0), z_dir=(1, 0, 0))
            cuts.append(extrude(plane * SlotOverall(10, 2.8), amount=4))
    return cuts


def _top_slots(lay: Layout, z: float, depth: float, display: Display | None) -> list[Part]:
    """Horizontal vent bands around a continuous control strip."""
    avoid = [f.bounding_box() for f in _artwork(lay, FDM)[: -len(_lines(lay))]]
    avoid += [_jack_opening(lay, o.ref).bounding_box() for o in lay.openings if o.kind == "rj45"]
    sw = lay.board.box(BUTTON).center()
    avoid.append((Pos(sw.X, sw.Y) * Circle(CAP_FLANGE_D / 2)).bounding_box())
    if display:
        avoid.append(
            (
                Pos(lay.display_x, lay.display_y) * Rectangle(OLED.pcb[0] + 4, OLED.pcb[1] + 4)
            ).bounding_box()
        )
    slots = []
    rows = (12, 18, 24, 30, 36, -33, -38)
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


def mainboard_layout() -> Layout:
    return layout(load(STEP))


def cm5_layout() -> Layout:
    """The CM5 build: one base and lid for the main board and the CM5 side board."""
    main = load(STEP)
    both = pair(main, side_board(main))
    lay = layout(both, ports=PORTS | SIDE_PORTS)
    lay.battery = battery_seat(both, lay.split)
    return lay


def assemble(lay: Layout, process: Process, lid_names: tuple[str, ...] = tuple(LIDS)) -> Assembly:
    return Assembly(
        lay,
        process,
        base(lay, process),
        {name: lid(lay, LIDS[name], process) for name in lid_names},
        cap(lay, process),
    )


def main() -> None:
    import argparse

    from .viewer import show

    parser = argparse.ArgumentParser(description="Open a case in OCP CAD Viewer.")
    parser.add_argument("--cm5", action="store_true", help="show the CM5 build instead")
    parser.add_argument("--process", choices=PROCESSES, default="fdm")
    args = parser.parse_args()
    show(assemble(cm5_layout() if args.cm5 else mainboard_layout(), PROCESSES[args.process]))


if __name__ == "__main__":
    main()
