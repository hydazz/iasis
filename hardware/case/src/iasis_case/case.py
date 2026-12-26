"""Build the enclosure from the KiCad board outline and component positions.

The lid forms the outer walls. Screws pass through the base and board into brass inserts in
the lid's posts. Dimensions are in mm in the board coordinate system."""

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
    Color,
    Compound,
    Cone,
    Cylinder,
    Face,
    FontStyle,
    GeomType,
    Part,
    Plane,
    Polygon,
    Pos,
    Rectangle,
    RectangleRounded,
    Rot,
    Sketch,
    SlotOverall,
    Text,
    Vector,
    Wire,
    chamfer,
    extrude,
    fillet,
)

from .artwork import icon
from .battery import Battery
from .battery import seat as battery_seat
from .board import Board, load
from .display import OLEDModule
from .side import CARRIER_CORNERS, Pair, pair
from .side import assemble as side_board

MARK_DEPTH = 0.4
CAP_GAP = 0.10  # radial clearance in the lid
SKIRT_GAP = 0.15  # each side of the fixed switch housing
BASE_GAP = 0.12  # each side of the inset base

CLEARANCE = 0.3  # board edge to the end walls
END_CLEARANCE = 0.5  # board edge to the port walls, which pass the USB mouths as the shell lifts
PORT_FACE = 1.8  # board edge to the port faces, set by the plug shoulders
PORT_FIT = 0.30  # each side of the metal shell
SHOULDER_GAP = 0.05  # minimum fully seated plug shoulder to exterior wall
HEADROOM = 1.2  # clearance above the tallest part
MIN_GAP = 0.3  # smallest gap between the case and a part

WALL = 1.6
TOP = 1.6
FLOOR = 2.0
RIB_INSET, RIB_WIDTH = 0.6, 1.8  # measured from the board edge
FLOOR_DEPTH = 3.4  # base top to PCB underside; clears the foot heads
TOP_CHAMFER = 0.8  # 45 degrees, supported when the lid prints face down
BASE_CHAMFER = 0.12
SKIRT_CHAMFER = 0.2
PORT_EDGE_R = 0.5  # outer edge of each USB-C opening
FOOT_D, FOOT_H = 12.7, 1.5  # Heyco G2007 push-in bumper
FOOT_HOLE, FOOT_LAND, FOOT_HEAD_D = 4.0, 2.6, 6.4
FOOT_NECK_MAX, FOOT_HEAD_H = 2.8, 2.0

HOLE_D = 3.2  # M3 board mounting hole
PCB_T = 1.6  # finished board thickness
STANDOFF_FLARE = 1.2  # radial spread and height at a screw standoff's root
STANDOFF_D = 6.6  # inside the mounting holes' 7 mm underside courtyard
# Knurled brass insert, M3 × 4 × 5 mm.
INSERT_D, INSERT_L = 4.0, 5.0
INSERT_HOLE_D, INSERT_HOLE_DEPTH = 3.6, 7.0
POST_D = INSERT_HOLE_D + 2 * 3.0
POST_TIP_D = 6.8  # clears parts beside the mounting holes at the PCB face

SCREW_D, SCREW_L = 3.0, 10.0  # M3 × 10 ISO 7380-1 button head
SCREW_HEAD_D, SCREW_HEAD_H = 5.7, 1.65
SCREW_CLEAR, HEAD_CLEAR = 3.2, 6.3
HEAD_RIM = 0.8  # solid perimeter around the screw pocket
HEAD_RECESS = 2.0  # head bearing face above the base underside

PORTS = {
    "J1261": ("usb-c", "1"),
    "J1361": ("usb-c", "2"),
    "J1461": ("usb-c", "3"),
    "J1561": ("usb-c", "4"),
    "J1661": ("usb-c", "5"),
    "J901": ("usb-c", "HOST"),
    "J1001": ("usb-c", "POWER"),
}

SIDE_PORTS = {
    "S:J401": ("usb-c", "ACCESSORY"),
    "S:J501": ("usb-c", "SERVICE"),
    "S:J601": ("rj45", "ETHERNET"),
}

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
BRACKET_GAP = 0.05  # captive between wall and posts, and between PCB and roof
TAB_GAP = 0.15  # each side between the front posts
BUTTON = "SW1171"
CAP_D, CAP_FLANGE_D = 10.0, 15.0
CAP_LIFT, CAP_PROUD = 0.2, 0.2  # the flange meets the lid after CAP_LIFT
CAP_BORE = CAP_D + 2 * CAP_GAP
SWITCH_WIDTH, SWITCH_BODY_H = 6.0, 3.8  # PTS645 fixed housing
SKIRT_DEPTH, SKIRT_WALL = 1.8, 1.3
BUTTON_TRAVEL = 0.6  # swept volume for the fit check


@dataclass(frozen=True)
class Display:
    """Module dimensions relative to the PCB centre, with the flex toward the front."""

    pcb: tuple[float, float, float]  # x, y, thickness
    glass: float  # thickness at the border
    active: tuple[float, float, float, float]  # active centre X/Y, width, height
    back: float  # tallest part under the PCB, connector included
    locators: tuple[tuple[float, float], ...]
    sockets: tuple[tuple[float, float], ...]


# Dimensions from the Adafruit 938 board, fabrication drawing and STEP model.
OLED = Display(
    pcb=(35.56, 33.02, 1.57),
    glass=1.5,
    active=(0.0, 2.11, 29.42, 14.70),
    back=3.0,  # the JST-SH sockets
    locators=((-15.24, -13.97), (15.24, 13.97)),
    sockets=((-15.24, 13.97), (15.24, -13.97)),
)
DISPLAY_OVER = ("J1361", "J1461")  # centred between ports 2 and 3
WINDOW_MARGIN = 0.5  # window beyond the active area, each side and rear
WINDOW_FRONT_MARGIN = 0.8  # shows the whole active area from 45 degrees in front
WINDOW_BEVEL = 1.4  # 45 degree chamfer round the window's outer edge
GLASS_GAP = 0.4  # clearance for the folded flex
PIN_D, SOCKET_D = 2.3, 2.4
PIN_EMBED = 2.4
PIN_HEAD_D, PIN_HEAD_H = 4.8, 1.2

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
    kind: str  # usb-c or rj45
    label: str | None
    x: float
    z: float
    width: float
    height: float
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


@dataclass(frozen=True)
class Fastener:
    """A screw up through the base and board into a brass insert in a lid post."""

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

    def insert(self, seat: float) -> Part:
        """Flush with the post face, which bears on the board top."""
        body = Pos(self.x, self.y, seat) * Cylinder(INSERT_D / 2, INSERT_L, align=BASE)
        body -= Pos(self.x, self.y, seat - 0.1) * Cylinder(SCREW_D / 2, INSERT_L + 0.2, align=BASE)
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
    def top_out(self) -> float:
        return self.top_inside + TOP

    @property
    def post_height(self) -> float:
        return self.top_inside - self.seat + 0.1  # overlap the roof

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
        top = max(top, local_top + MIN_GAP + OLED.back + thickness + OLED.glass + GLASS_GAP)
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

    @property
    def display_face(self) -> float:
        """Glass-side face of the OLED PCB, seated against the lid posts."""
        return self.top_inside - GLASS_GAP - OLED.glass

    @cached_property
    def display(self) -> OLEDModule:
        return OLEDModule(self.display_x, self.display_y, self.display_face)

    @cached_property
    def fasteners(self) -> tuple[Fastener, ...]:
        every = [(sx, sy) for sx in (-1, 1) for sy in (-1, 1)]
        boards = [(self.holes, every)]
        if self.divider_x is not None:
            carrier = [h for h in self.holes if h.X < self.divider_x]
            main = [h for h in self.holes if h.X > self.divider_x]
            boards = [(carrier, CARRIER_CORNERS), (main, every)]
        corners = [
            max(holes, key=lambda h: sx * h.X + sy * h.Y)
            for holes, signs in boards
            for sx, sy in signs
        ]
        return tuple(Fastener(h.X, h.Y, self.z_bottom + HEAD_RECESS) for h in corners)

    @cached_property
    def carrier_rests(self) -> list[Vector]:
        """The carrier also rests on the mounting holes that don't take case screws."""
        if self.divider_x is None:
            return []
        screws = {(f.x, f.y) for f in self.fasteners}
        return [h for h in self.holes if h.X < self.divider_x and (h.X, h.Y) not in screws]

    @property
    def hardware(self) -> list[Compound]:
        return [
            Compound([f.screw, f.insert(self.seat)], label="M3 screw and insert")
            for f in self.fasteners
        ]


@dataclass
class Lid:
    part: Part
    markings: Compound  # flush inlays for the second colour


@dataclass
class Assembly:
    lay: Layout
    base: Part
    lids: dict[str, Lid]
    cap: Part
    bracket: Part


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
    return Opening(
        ref, kind, label, nose.center().X, nose.center().Z,
        nose.size.X + 2 * PORT_FIT, nose.size.Z + 2 * PORT_FIT, y_face, y_wall,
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


def base(lay: Layout) -> Part:
    """The plate inside the shell, carrying the board on standoffs."""
    z0 = lay.z_bottom
    floor_top = lay.split
    plate = Face(Wire(lay.cavity.outer_wire().offset_2d(-BASE_GAP)))
    body = extrude(Pos(0, 0, z0) * plate, amount=FLOOR)
    body = chamfer(body.edges().group_by(Axis.Z)[0], BASE_CHAMFER)
    body = chamfer(body.edges().group_by(Axis.Z)[-1], 0.35)
    # A continuous upstand ties the edges together without loading the PCB.
    height = lay.support_z - floor_top
    outline = lay.board.outline().outer_wire()
    outer = cast(Wire, outline.offset_2d(-RIB_INSET))
    inner = cast(Wire, outline.offset_2d(-RIB_INSET - RIB_WIDTH))
    rib = Face(outer, [inner])
    body += extrude(Pos(0, 0, floor_top) * rib, amount=height - MIN_GAP, dir=Z_UP)

    board_area = extrude(Pos(0, 0, floor_top) * Face(outline), amount=height, dir=Z_UP) & extrude(
        Pos(0, 0, floor_top) * plate, amount=height
    )
    pad = Cylinder(STANDOFF_D / 2, height, align=BASE)
    post = pad + Cone(STANDOFF_D / 2 + STANDOFF_FLARE, STANDOFF_D / 2, STANDOFF_FLARE, align=BASE)
    supports = [Pos(f.x, f.y, floor_top) * post for f in lay.fasteners]
    supports.extend(Pos(h.X, h.Y, floor_top) * pad for h in lay.carrier_rests)
    body += Compound(supports) & board_area
    for x, y in _foot_centres(lay):
        body += Pos(x, y, floor_top - 0.1) * Cylinder(4.1, FOOT_LAND - FLOOR + 0.1, align=BASE)
        bore = Pos(x, y, z0 - 0.1) * Cylinder(FOOT_HOLE / 2, FOOT_LAND + 0.2, align=BASE)
        # The tapered entry compresses the rubber head before the straight retaining bore.
        entry = Pos(x, y, z0) * Cone(FOOT_HOLE / 2 + 0.6, FOOT_HOLE / 2, 0.6, align=BASE)
        body -= bore + entry
    for f in lay.fasteners:
        # Carry the bridge roof past the clipped standoff at the board edge.
        body += Pos(f.x, f.y, z0) * Cylinder(
            HEAD_CLEAR / 2 + HEAD_RIM, HEAD_RECESS + 0.6, align=BASE
        )
        body -= _head_cut(lay, f)
    if lay.battery is not None:
        body -= lay.battery.pocket + lay.battery.channel
    body.label = "base"
    return cast(Part, body)


def _head_cut(lay: Layout, f: Fastener) -> Part:
    """Round counterbore with two 0.2 mm bridge layers under the shank bore."""
    cut = Pos(f.x, f.y, lay.z_bottom - 0.1) * Cylinder(
        HEAD_CLEAR / 2, f.bearing - lay.z_bottom + 0.1, align=BASE
    )
    bridge = Cylinder(HEAD_CLEAR / 2, 0.3, align=BASE) & Box(
        SCREW_CLEAR, HEAD_CLEAR, 0.3, align=BASE
    )
    cut += Pos(f.x, f.y, f.bearing - 0.1) * bridge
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
    for f in lay.fasteners:
        shell -= Pos(f.x, f.y, lay.z_bottom - 0.1) * Cylinder(
            HEAD_CLEAR / 2 + HEAD_RIM + BASE_GAP, HEAD_RECESS + 0.7 + BASE_GAP, align=BASE
        )
    return cast(Part, shell)


def _post_envelope(lay: Layout, gap: float = 0) -> Cone:
    return Cone(POST_TIP_D / 2 + gap, POST_D / 2 + gap, lay.post_height, align=BASE)


def _posts(lay: Layout) -> Part:
    top_in = lay.top_inside
    outside = extrude(Pos(0, 0, lay.seat) * _outline(lay), amount=top_in - lay.seat + 1)
    post = _post_envelope(lay)
    post -= Cylinder(INSERT_HOLE_D / 2, INSERT_HOLE_DEPTH, align=BASE)
    return cast(Part, Compound([Pos(f.x, f.y, lay.seat) * post for f in lay.fasteners]) & outside)


def lid(lay: Layout, display: Display | None) -> Lid:
    top_in, top_out = lay.top_inside, lay.top_out
    shell = _shell(lay) + _posts(lay)
    cuts: list[Part] = [_usb_cut(o) for o in lay.openings if o.kind == "usb-c"]
    # The Ethernet jack stands taller than the roof, so the lid opens over its footprint
    # from the bottom of its opening up.
    cuts += [
        extrude(Pos(0, 0, o.z - o.height / 2) * _jack_opening(lay, o.ref),
                amount=top_out - o.z + o.height / 2 + 1)
        for o in lay.openings
        if o.kind == "rj45"
    ]  # fmt: skip
    cuts += _top_slots(lay, top_in - 1, TOP + 2, display)
    if lay.divider_x is not None:
        cuts += _side_intakes(lay)
    sw = lay.board.box(BUTTON).center()
    cuts.append(Pos(sw.X, sw.Y, top_in - 1) * Cylinder(CAP_BORE / 2, TOP + 2, align=BASE))
    if display:
        window = _window(lay, display)
        seats, sockets = _oled_seats(lay)
        shell += seats
        cuts.extend([window, *sockets])
    cuts.extend(extrude(Pos(0, 0, top_out) * line, amount=-MARK_DEPTH) for line in _lines(lay))
    markings = _markings(lay)
    shell -= Compound([*cuts, markings])
    shell.label = "oled lid" if display else "lid"
    return Lid(cast(Part, shell), markings)


def cap(lay: Layout) -> Part:
    """The skirt guides the cap on the switch housing and the flange retains it under the lid."""
    sb = lay.board.box(BUTTON)
    c = sb.center()
    cone = (CAP_FLANGE_D - CAP_D) / 2
    cone_bottom = lay.top_inside - CAP_LIFT - (CAP_FLANGE_D - CAP_BORE) / 2
    flange_bottom = cone_bottom - 1.0
    lower = sb.min.Z + SWITCH_BODY_H - SKIRT_DEPTH
    pocket = SWITCH_WIDTH + 2 * SKIRT_GAP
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


def led_bracket(lay: Layout) -> Part:
    """Six open-bottom cups joined above the USB sockets. Print front face down."""
    # Y from the inside front wall, Z from the populated face of the board.
    wall = lay.cavity.bounding_box().min.Y
    front = BRACKET_GAP
    roof = lay.top_inside - lay.seat
    top = roof - BRACKET_GAP
    xs = {ref: lay.board.box(ref).center().X for ref in LIGHTS}

    def block(x0: float, x1: float, y0: float, y1: float, z0: float, z1: float) -> Part:
        return Pos((x0 + x1) / 2, (y0 + y1) / 2, z0) * Box(x1 - x0, y1 - y0, z1 - z0, align=BASE)

    rail_back, rail_top = 2.85, 5.65
    rail = block(min(xs.values()), max(xs.values()), front, rail_back, 3.65, rail_top)
    # Bridge above the capacitor, then close the relief at 45 degrees.
    relief = extrude(
        Polygon(
            (-2.7, 2.65),
            (2.7, 2.65),
            (2.7, 2.85),
            (1.6, 3.95),
            (-1.6, 3.95),
            (-2.7, 2.85),
            align=None,
        ),
        amount=0.85,
    )
    for ref, x in xs.items():
        # The five port LEDs have a socket on the right. The status LED sits beside R1171.
        right = 4.1 if ref == "D1170" else 4.05
        cup = block(-4.1, right, front, 3.85, front, rail_top)
        cup -= block(-2.7, 2.7, 0, 2.65, 0, 2.8)
        cup -= relief
        if ref == "D1170":
            cup -= block(-5, -2.4, 2.85, 4, 0, 0.85)
        rail += Pos(x) * cup

    # The tapered posts are widest when the bracket seats against the roof.
    radius = (POST_TIP_D + (POST_D - POST_TIP_D) * roof / lay.post_height) / 2
    tab = radius + TAB_GAP
    posts = [f for f in lay.fasteners if f.y < 0 and (lay.divider_x is None or f.x > lay.divider_x)]
    left_post, right_post = sorted(posts, key=lambda f: f.x)
    # Relieve the backs of the end cups before adding the locating shoulders.
    post_clearance = _post_envelope(lay, TAB_GAP)
    for post, side in ((left_post, -1), (right_post, 1)):
        y = post.y - wall
        rail -= Pos(post.x, y) * post_clearance
        end = block(-tab - 2.75, 0.6, front, y - radius - BRACKET_GAP, 4, top)
        end += block(-tab - 2.75, -tab, front, y + 1.05, 4, top)
        rail += Pos(post.x) * (end if side == 1 else end.mirror(Plane.YZ))

    # Support the span against the lid while the case is upside down.
    centre = (left_post.x + right_post.x) / 2
    rail += block(centre - 1.5, centre + 1.5, front, rail_back, rail_top, top)

    # Trim the end cups to the corner radii throughout the bracket's lateral travel.
    rail = Pos(0, wall, lay.seat) * rail
    inside = Face(Wire(lay.cavity.outer_wire().offset_2d(-BRACKET_GAP)))
    clearance = extrude(inside, amount=lay.top_inside, dir=Z_UP)
    for dx in (-TAB_GAP, TAB_GAP):
        rail &= Pos(dx) * clearance
    rail.label = "LED bracket"
    rail.color = Color("black")
    return cast(Part, rail)


def _pin_stem(length: float) -> Part:
    stem = Cylinder(PIN_D / 2, length - 0.4, align=BASE)
    tip = Pos(0, 0, length - 0.4) * Cone(PIN_D / 2, PIN_D / 2 - 0.2, 0.4, align=BASE)
    return cast(Part, stem + tip)


def _oled_seats(lay: Layout) -> tuple[Compound, list[Part]]:
    pad = Cylinder(2.3, lay.top_inside - lay.display_face + 0.1, align=BASE)
    locator = pad + Rot(X=180) * _pin_stem(OLED.pcb[2])
    seats = [Pos(dx, dy) * locator for dx, dy in OLED.locators]

    bore = Cylinder(SOCKET_D / 2, PIN_EMBED + 0.2, align=BASE)
    entry = Pos(0, 0, -0.01) * Cone(SOCKET_D / 2 + 0.2, SOCKET_D / 2, 0.21, align=BASE)
    place = Pos(lay.display_x, lay.display_y, lay.display_face)
    seats.extend(Pos(dx, dy) * pad for dx, dy in OLED.sockets)
    sockets = [cast(Part, place * Pos(dx, dy) * (bore + entry)) for dx, dy in OLED.sockets]
    return place * Compound(seats), sockets


def display_pin() -> Part:
    """Print head-down. The shoulder bears on the back of the OLED PCB."""
    head = Cylinder(PIN_HEAD_D / 2, PIN_HEAD_H, align=BASE)
    stem = Pos(0, 0, PIN_HEAD_H) * _pin_stem(OLED.pcb[2] + PIN_EMBED)
    pin = cast(Part, head + stem)
    pin.label = "OLED pin"
    return pin


def display_pins(lay: Layout) -> list[Part]:
    z = lay.display_face - OLED.pcb[2] - PIN_HEAD_H
    pin = display_pin()
    return [Pos(lay.display_x + dx, lay.display_y + dy, z) * pin for dx, dy in OLED.sockets]


def _window(lay: Layout, d: Display) -> Part:
    top_in, top_out = lay.top_inside, lay.top_out
    x = lay.display_x
    ax, ay, aw, ah = d.active
    w, h = aw + 2 * WINDOW_MARGIN, ah + WINDOW_MARGIN + WINDOW_FRONT_MARGIN
    wy = ay + (WINDOW_MARGIN - WINDOW_FRONT_MARGIN) / 2
    window = extrude(Pos(x + ax, wy, top_in - 1) * Rectangle(w, h), amount=TOP + 2)
    bevel = Pos(x + ax, wy, top_out - WINDOW_BEVEL) * Rectangle(w, h)
    window += extrude(bevel, amount=WINDOW_BEVEL + 1, taper=-45)

    return Pos(0, lay.display_y) * cast(Part, window)


def _usb_cut(o: Opening) -> Part:
    start = o.plane(o.y_wall - o.inward)  # 1 mm outside
    profile = RectangleRounded(o.width, o.height, min(o.height / 2 - 0.01, 1.5))
    cut = extrude(start * profile, amount=-(WALL + 2))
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


def _artwork(lay: Layout) -> list[Sketch]:
    """Two-colour inlays for the port icons, status mark and wordmark."""
    host, power, first = (lay.board.box(ref).center() for ref in ("J901", "J1001", "J1261"))
    status = lay.board.box("D1170").center()
    sw = lay.board.box(BUTTON).center()
    marks = [
        Pos(host.X, lay.y_rear - 7) * icon("laptop-minimal"),
        Pos(power.X, lay.y_rear - 7) * icon("plug"),
        Pos(first.X, lay.y_front + 7) * Circle(1),
        Pos(status.X, lay.y_front + 7) * icon("activity", size=5.5),
        Pos(lay.control_left + 15, sw.Y)
        * Text(WORDMARK, font_size=WORDMARK_SIZE, font_style=FontStyle.BOLD),
    ]
    for ref, symbol in (("S:J401", "usb"), ("S:J501", "square-terminal")):
        if ref in lay.ports:
            marks.append(Pos(lay.board.box(ref).center().X, lay.y_rear - 7) * icon(symbol, size=8))
    return marks


def _lines(lay: Layout) -> list[Sketch]:
    """Two lines frame the control row, and the CM5 build marks the join between boards."""
    left, right = lay.control_left, lay.length / 2 - 10
    lines = []
    for y in (2, -21):
        lines.append(Pos((left + right) / 2, y) * SlotOverall(right - left, LINE_W))
    if lay.divider_x is not None:
        lines.append(Pos(lay.divider_x, 0) * RectangleRounded(LINE_W, lay.width - 20, 0.39))
    return lines


def _markings(lay: Layout) -> Compound:
    top = lay.top_out
    marks = Compound([extrude(Pos(0, 0, top) * face, amount=-MARK_DEPTH) for face in _artwork(lay)])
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
    avoid = [f.bounding_box() for f in _artwork(lay)]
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
STEP = BOARDS / "board.step"


def standard_layout() -> Layout:
    return layout(load(STEP))


def cm5_layout() -> Layout:
    """The CM5 build: one base and lid for the main board and the CM5 side board."""
    main = load(STEP)
    both = pair(main, side_board(main))
    lay = layout(both, ports=PORTS | SIDE_PORTS)
    lay.battery = battery_seat(both, lay.split)
    return lay


def assemble(lay: Layout, lid_names: tuple[str, ...] = tuple(LIDS)) -> Assembly:
    return Assembly(
        lay,
        base(lay),
        {name: lid(lay, LIDS[name]) for name in lid_names},
        cap(lay),
        led_bracket(lay),
    )
