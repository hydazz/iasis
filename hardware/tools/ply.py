"""Export PCB, connector shell and component meshes with the same origin as the case."""

from board import cli, parser, paths, version_args
from iasis_case.board import load
from iasis_case.case import PORTS, SIDE_PORTS
from iasis_case.side import SIDE

BOARD = (
    "--no-components",
    "--include-tracks",
    "--include-pads",
    "--include-zones",
    "--include-silkscreen",
    "--include-soldermask",
    # The silkscreen runs over filled and capped vias.
    "--fill-all-vias",
)
MODELS = ("--no-board-body", "--subst-models", "--no-dnp", "--component-filter")


def main():
    board, output = paths(parser(__doc__).parse_args())
    model = load(output / "board.step")
    ports = {
        "iasis": PORTS,
        "cm5": {ref.removeprefix(SIDE): port for ref, port in SIDE_PORTS.items()},
    }[board.stem]
    shells = {ref for ref, (kind, _) in ports.items() if kind != "pin"}
    exports = {
        "pcb": BOARD,
        "shells": (*MODELS, ",".join(sorted(shells))),
        "parts": (*MODELS, ",".join(sorted(model.parts.keys() - shells))),
    }
    # KiCad and the case model use opposite Y directions.
    origin = model.origin.position
    centre = ("--user-origin", f"{-origin.X:g}x{origin.Y:g}mm")
    for name, options in exports.items():
        cli("pcb", "export", "ply", "--force", *centre, *version_args(board), *options,
            "-o", output / f"{name}.ply", board)  # fmt: skip


if __name__ == "__main__":
    main()
