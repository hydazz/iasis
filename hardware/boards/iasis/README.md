# Iasis board

The main board connects five target USB-C ports to a host and controls their power and DFU signalling. It has a USB-C power input, a charging supply for each port and a socket for the optional [CM5 carrier](../cm5/README.md).

On host power, all five targets share a current limit set by the host’s USB-C advertisement. If their combined load in recovery or restore exceeds it, connect a supply to the board’s charging input or disconnect some targets before retrying. Default USB power, including A-to-C, requires the charging input to power targets. [Port power limits](../../../crates/firmware/README.md#port-power).

<img src="board.png" alt="Iasis main PCB, top side" width="400">

## Fabrication files

Install the [development tools](../../../README.md#build), including KiCad 10 and its standard libraries, then run from the repository root:

```sh
mise run //hardware/boards/iasis:lint
mise run //hardware/boards/iasis:fab
```

Outputs go to `build/boards/iasis/`. Both populations use the same `gerbers.zip`:

| Population | Assembly files                   | Includes                                                    |
| ---------- | -------------------------------- | ----------------------------------------------------------- |
| Default    | `bom.csv`, `cpl.csv`             | Every part, including the CM5 socket and its protected feed |
| NoCM5      | `bom-NoCM5.csv`, `cpl-NoCM5.csv` | Every part except the CM5 socket and its feed               |

The CM5 build uses the default population plus the separate carrier.

## JLCPCB order

| Setting           | Value                                         |
| ----------------- | --------------------------------------------- |
| Layers / size     | 6 / 133 × 102 mm                              |
| Thickness         | 1.6 mm; stackup finished thickness 1.54 mm    |
| Stackup           | `JLC06161H-3313`                              |
| Colour / finish   | Green / ENIG                                  |
| Via covering      | Epoxy filled and capped                       |
| Minimum via hole  | 0.3 mm                                        |
| Impedance control | No requirement                                |
| PCB mark          | Remove mark                                   |
| Assembly          | Economic PCBA, top side, JLCPCB tooling holes |
| Parts             | Customer-selected                             |

Keep green, ENIG and 1.6 mm for the six-layer [Economic assembly combination](https://jlcpcb.com/capabilities/pcb-assembly-capabilities). The USB pairs use the specified stackup; do not substitute another one.

Upload `gerbers.zip` and the matching BOM/CPL pair. Before ordering:

1. Select the USB-C connector rows (`J1001`, `J401–J901`); they can be left unchecked after upload.
2. Check part matches, stock and Economic eligibility. Replace unsuitable parts in the schematic and regenerate the exports.
3. Inspect **Component Placements**, including polarity and connector orientation. If **Align** moves a part off its pads, fix the [placement correction](../../tools/README.md#placement-corrections) and export again.
4. Enable **Confirm Parts Placement** and disable automatic confirmation.

## Design files and revisions

Open `iasis.kicad_pro` in KiCad. Shared symbols, footprints and models are in `../../shared`, with their licence notices.

Use `mise run //hardware/boards/iasis:step` for the populated STEP and `:preview` for `board.png`. The [board tools](../../tools/README.md) describe the exports and checks.

`version.txt` holds the board's version, which the title blocks and the underside silkscreen print. Both populations share it. Each ordered version is a release tagged `iasis-board-v<version>` with its `gerbers.zip`, BOM and placement files attached. Revision A, the first order, is version 1.0.0; its files are in the `iasis-rev-a` release. Software versions are separate.
