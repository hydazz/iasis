# Board Tools

## Setup

Install [mise](https://mise.jdx.dev/) and KiCad 10 with its standard libraries. Set up the project from the repository root.

```sh
mise install
mise run deps
```

The board tasks find `kicad-cli` on `PATH`. Set `KICAD_CLI` to use another executable. Run `mise run //hardware/boards/iasis:fab` for the mainboard, or replace `iasis` with `cm5` for the carrier.

| Task      | Output                                                                                                        |
| --------- | ------------------------------------------------------------------------------------------------------------- |
| `fab`     | Gerbers and drills in `gerbers.zip`, BOM and placement CSVs, underside SVG and KiCad board, project and rules |
| `step`    | Populated `board.step`                                                                                        |
| `preview` | `board.png` beside the source PCB                                                                             |
| `lint`    | `drc.json` and `erc.json`, including the PCB-to-schematic parity check                                        |

Each board writes to its own directory under `build/boards/`. Run `lint` before `fab` to check the design with refilled zones. Export uses the saved PCB. Set the revision in the board's `version.txt` for the title blocks and silkscreen.

## Placement Corrections

JLCPCB and KiCad sometimes place a footprint's origin on different parts of the package. Each row in [jlc_corrections.csv](jlc_corrections.csv) matches an LCSC part number and KiCad footprint.

| Field      | Value                                                                                            |
| ---------- | ------------------------------------------------------------------------------------------------ |
| `rotation` | Counter-clockwise angle to add, in degrees                                                       |
| `x`, `y`   | EasyEDA origin relative to the unrotated KiCad footprint, in mm, with Y increasing down the page |

Measure the offset against numbered pads. The exporter rotates it with the final placement. Check the result in JLCPCB's placement viewer. Remeasure corrections for a part moved to the underside.
