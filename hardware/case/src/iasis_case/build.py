"""Export print-ready STLs and STEP assemblies for both case sizes."""

import argparse
from pathlib import Path

from build123d import Rot
from build123d.topology.shape_core import Shape

from . import board as kicad
from . import case, display, printing

BUILD = Path(__file__).resolve().parents[4] / "build" / "case" / "iasis"


def write(prefix: str, a: case.Assembly, output: Path) -> Path:
    lay = a.lay
    printing.export(f"{prefix}base", a.base, output)
    printing.export(f"{prefix}button", a.cap, output, rotation=Rot(X=180))
    printing.export(f"{prefix}led-bracket", a.bracket, output, rotation=Rot(X=90))
    for name, lid in a.lids.items():
        # Keep the rear ports facing the back of the bed with the lid face down.
        printing.export(
            f"{prefix}lid" + ("" if name == "plain" else f"-{name}"),
            lid.part,
            output,
            lid.markings,
            rotation=Rot(Y=180),
        )
    extra: list[Shape] = [a.base, a.cap, a.bracket, *case.feet(lay), *lay.hardware]
    extra += getattr(lay.board, "fitted", [])
    if lay.battery is not None:
        extra += [lay.battery.pack, lay.battery.lead, lay.battery.plug]
    for lid in a.lids.values():
        extra.append(lid.part)
        extra.append(lid.markings)
    attach = list(getattr(lay.board, "attach", []))
    if "oled" in a.lids:
        attach.append((display.STEP, lay.board.origin.inverse() * lay.display.place))
        extra.extend(case.display_pins(lay))
    step = output / f"iasis-{prefix}case.step"
    kicad.export_assembly(lay.board, extra, step, attach)
    return step


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, help="build output directory")
    args = parser.parse_args()
    output = args.output.resolve() if args.output else BUILD
    layouts = {"": case.mainboard_layout(), "cm5-": case.cm5_layout()}
    printing.export("display-pin", case.display_pin(), output)
    for prefix, lay in layouts.items():
        print(write(prefix, case.assemble(lay), output))


if __name__ == "__main__":
    main()
