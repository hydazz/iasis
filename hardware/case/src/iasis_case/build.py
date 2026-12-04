"""Export print-ready STLs and STEP assemblies for both cases in both processes."""

import argparse
from pathlib import Path

from build123d import Rot
from build123d.topology.shape_core import Shape

from . import board as kicad
from . import case, printing

BUILD = Path(__file__).resolve().parents[4] / "build" / "case" / "iasis"


def write(prefix: str, a: case.Assembly, output: Path) -> Path:
    lay, fdm = a.lay, a.process is case.FDM
    printing.export(f"{prefix}base", a.base, output)
    printing.export(f"{prefix}button", a.cap, output, rotation=Rot(X=180))
    for name, lid in a.lids.items():
        # Rotating about Y puts Bambu Studio's aligned seam on a corner of the lid.
        printing.export(
            f"{prefix}lid" + ("" if name == "plain" else f"-{name}"),
            lid.part,
            output,
            lid.markings if fdm else None,
            rotation=Rot(Y=180),
        )
    extra: list[Shape] = [a.base, a.cap, *case.feet(lay), *lay.hardware]
    extra += getattr(lay.board, "fitted", [])
    if lay.battery is not None:
        extra += [lay.battery.pack, lay.battery.lead, lay.battery.plug]
    for lid in a.lids.values():
        extra.append(lid.part)
        if fdm:
            extra.append(lid.markings)
        if lid.module is not None:
            extra.append(lid.module)
    step = output / f"iasis-{prefix}case.step"
    kicad.export_assembly(lay.board, extra, step, getattr(lay.board, "attach", None))
    return step


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, help="build output directory")
    args = parser.parse_args()
    output = args.output.resolve() if args.output else BUILD
    layouts = {"": case.mainboard_layout(), "cm5-": case.cm5_layout()}
    for process in case.PROCESSES.values():
        directory = output / process.name
        for old in directory.glob("*.stl"):
            old.unlink()
        for prefix, lay in layouts.items():
            print(write(prefix, case.assemble(lay, process), directory))


if __name__ == "__main__":
    main()
