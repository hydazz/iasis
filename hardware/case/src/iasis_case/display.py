"""Adafruit 938 OLED assembly in case coordinates."""

from pathlib import Path

from build123d import Axis, Compound, Pos, Rot, import_step

STEP = Path(__file__).with_name("models") / "Adafruit_938.step"


class OLEDModule:
    def __init__(self, x: float, y: float, face: float):
        # Adafruit places the glass on the -Z side of the PCB, with the flex along Y=0.
        model = import_step(STEP)
        pcb = next(s for s in model.children if s.label == "Board")
        panel = next(s for s in model.children if s.label.startswith("UG-"))
        centre = pcb.bounding_box().center()
        self.place = Pos(x, y, face) * Rot(Y=180) * Pos(-centre.X, -centre.Y)
        self.module = self.place * model
        self.pcb = self.place * pcb
        self.components = Compound(
            [self.place * s for s in model.children if s is not panel and s is not pcb]
        )
        self.glass, self.flex = sorted((self.place * panel).solids(), key=lambda s: -s.volume)
        self.active = self.glass.faces().filter_by(Axis.Z).sort_by(Axis.Z)[-1]
