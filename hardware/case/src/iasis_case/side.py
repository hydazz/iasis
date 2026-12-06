"""Fit the CM5 carrier to the left of the main board with their rear edges and undersides aligned.
All assembly positions are in main-board coordinates."""

from dataclasses import dataclass, field
from pathlib import Path

from build123d import (
    Align,
    Box,
    Compound,
    Cylinder,
    Face,
    GeomType,
    Location,
    Part,
    Pos,
    RectangleRounded,
    Solid,
)

from .board import Board, load

STEP = Path(__file__).resolve().parents[4] / "build" / "boards" / "cm5" / "board.step"
GAP = 1.5  # main board left edge to side board right edge

# Module height includes the CM5 PCB, mounting gap and Waveshare CM4-HEATSINK 19623.
MODULE, MODULE_SEAT = (55.0, 40.0, 1.24 + 3.0 + 5.0), 1.5
# Allow 1.5 mm for components on top of the M.2 2280 card.
CARD, CARD_STANDOFF = (22.0, 80.0, 0.8 + 1.5), "H701"
CM5_HOLE_D = 2.7
SCREW_HEAD = (4.5, 1.65)  # M2.5 pan head under the board, diameter and height

SIDE = "S:"  # the side board's reference prefix in the CM5 build
# The case fastens three carrier corners, as x and y signs with the front at -y.
# The M.2 socket and card fill the front-right corner.
CARRIER_CORNERS = ((-1, -1), (-1, 1), (1, 1))

BASE = (Align.CENTER, Align.CENTER, Align.MIN)


@dataclass
class Side:
    board: Board  # in its own coordinates
    place: Location  # side board coordinates to main board coordinates
    fitted: dict[str, Part]  # envelopes for parts that aren't soldered to the board

    @property
    def body(self) -> Solid | Compound:
        return self.board.body.moved(self.place)

    @property
    def parts(self) -> Compound:
        return Compound(list(self.board.parts.values())).moved(self.place)


def assemble(main: Board, step: Path = STEP) -> Side:
    side = load(step)
    edge = -main.size.X / 2
    place = Location((edge - GAP - side.size.X / 2, (main.size.Y - side.size.Y) / 2, 0))

    holes = side.holes(CM5_HOLE_D)
    if len(holes) != 4:
        raise ValueError(f"expected the CM5's 4 {CM5_HOLE_D} mm holes, found {len(holes)}")
    c = sum(holes[1:], holes[0]) / 4
    span = [max(getattr(h, a) for h in holes) - min(getattr(h, a) for h in holes) for a in "XY"]
    size = MODULE[:2] if span[0] > span[1] else MODULE[1::-1]
    seat = side.body.bounding_box().max.Z + MODULE_SEAT
    module = Pos(c.X, c.Y, seat) * Box(size[0], size[1], MODULE[2], align=BASE)
    under = (Align.CENTER, Align.CENTER, Align.MAX)
    screws = Part([
        Pos(h.X, h.Y, 0) * Cylinder(SCREW_HEAD[0] / 2, SCREW_HEAD[1], align=under)
        for h in holes
    ])  # fmt: skip

    standoff = side.box(CARD_STANDOFF)
    end = standoff.center()
    card = Pos(end.X, end.Y - CARD[1] / 2, standoff.max.Z) * Box(*CARD, align=BASE)

    fitted = {"CM5 and cooler": module, "cooler screws": screws, "M.2 card": card}
    return Side(side, place, {name: shape.moved(place) for name, shape in fitted.items()})


@dataclass
class Pair(Board):
    """Both boards centred on their combined outline. Carrier part references have a SIDE prefix."""

    side: Side | None = None
    shift: Location = field(default_factory=Location)  # main board coordinates to these
    corner: float = 0.0

    @property
    def join_x(self) -> float:
        """Midpoint between the board edges in enclosure coordinates."""
        assert self.side is not None
        return self.side.body.bounding_box().max.X + GAP / 2 + self.shift.position.X

    def outline(self) -> Face:
        bb = self.body.bounding_box()
        return (
            Pos(bb.center().X, bb.center().Y) * RectangleRounded(bb.size.X, bb.size.Y, self.corner)
        ).face()

    @property
    def attach(self) -> list[tuple[Path, Location]]:
        """Carrier STEP placement relative to the original main-board STEP."""
        assert self.side is not None
        s = self.side
        return [(s.board.step, self.origin.inverse() * self.shift * s.place * s.board.origin)]

    @property
    def fitted(self) -> list[Compound]:
        assert self.side is not None
        return [self.parts[name] for name in self.side.fitted]


def pair(main: Board, side: Side) -> Pair:
    bodies = Compound([main.body, side.body])
    c = bodies.bounding_box().center()
    shift = Location((-c.X, -c.Y, 0))
    parts = {ref: p.moved(shift) for ref, p in main.parts.items()}
    parts |= {SIDE + ref: p.moved(shift * side.place) for ref, p in side.board.parts.items()}
    parts |= {
        name: Compound([shape.moved(shift)], label=name) for name, shape in side.fitted.items()
    }
    outlines = (main.outline(), side.board.outline())
    radii = [e.radius for o in outlines for e in o.edges() if e.geom_type == GeomType.CIRCLE]
    return Pair(
        bodies.moved(shift),
        parts,
        main.step,
        shift * main.origin,
        side=side,
        shift=shift,
        corner=min(radii, default=0.0),
    )
