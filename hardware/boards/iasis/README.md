# Iasis Mainboard

The mainboard uses a Microchip USB7206C for the 5-port USB-C hub and an RP2354 for per-port power control and USB PD signalling. It has a separate USB-C charging input and a side connector for the optional [CM5 carrier](../cm5/README.md).

<img src="../../renders/mainboard.webp" alt="Iasis mainboard" width="520">

## Controls

The dot on the case marks port 1. Tap the button to cycle through **All** and each occupied port. Unselected port lights dim.

Hold to open Actions. Tap to highlight the next action, or tap past the last one to return to your port selection. Hold to run the highlighted action. Only ports that can take that action stay bright. Faults always stay red.

| Status Light | Action                                                     |
| ------------ | ---------------------------------------------------------- |
| Blue         | Enter DFU on the selected devices.                         |
| Amber        | Reboot the selected devices.                               |
| Purple       | Ask the host to identify the selected devices for restore. |

DFU and reboot work without a host or screen. A Mac can also accept a reboot outside its DFU port. Restore requires the [host agent](../../../apps/README.md), which can use recovery for paired iPhones and iPads, including over Lightning.

Restore may restart a device into DFU or recovery during identification. When the status light blinks purple, the screen shows the identified count. **Hold for 3 seconds to erase and restore, or tap to cancel.** Confirmation follows the identified devices if they move ports. The host skips absent devices and replacements.

At rest, the status light is green when the host agent is connected and white when the hub is on its own. Red means a charging input or controller bus fault. It can flash red briefly as the power supply disconnects.

| Port Light     | Meaning                                            |
| -------------- | -------------------------------------------------- |
| Off            | Empty or switched off                              |
| White          | Device connected                                   |
| Green          | Device supports a hub action                       |
| Pulsing White  | DFU or reboot requested                            |
| Amber          | Waiting for power                                  |
| Purple         | Waiting for the host to report. Leave connected.   |
| Pulsing Purple | Job in progress, including setup. Leave connected. |
| Red            | Port fault                                         |

A port can flash green or red at the end of a job, then returns to showing readiness. Check the app or `iasis status` for the result on a hub without a screen.

Some cables keep the light white after you unplug the device. Check `iasis port show` for what the host sees. Set all 6 lights with `iasis hub brightness 35` (10–100%, default 50%). The hub remembers the setting.

### Screen

<img src="../../../crates/firmware/screen.svg" alt="Annotated hub screen" width="560">

Tap to select a port and read its current step, instruction or result. When there is no job, a charging port shows the agreed voltage, current and power. With **All** selected, the time estimate covers active installations.

| Port Label     | Meaning                                                        |
| -------------- | -------------------------------------------------------------- |
| `--`, `OFF`    | Empty or switched off                                          |
| `CONN`, `RDY`  | Connected or ready for a hub action                            |
| `BUSY`, `WAIT` | Action requested or waiting for power                          |
| `DFU`, `REC`   | DFU or recovery confirmed by the host                          |
| `REST`, `SET`  | Restore or revive in progress, or checking and advancing setup |
| `USER`         | Unlock, tap Trust or continue on the device                    |
| `HOLD`         | Waiting for an update from the host                            |
| `DONE`         | Job complete, including requested setup                        |
| `UNKN`         | Job ended without confirmation                                 |
| `FAIL`         | Port fault or failed job. Select the port for details.         |

## Power

For charging, connect a USB-C PD supply with a fixed 9, 12, 15 or 20 V profile to the power input. Leave it connected throughout a restore. Unplugging it cuts power to every port using that supply, even at 5 V.

| Supply                                                | Power Available to Targets                                             |
| ----------------------------------------------------- | ---------------------------------------------------------------------- |
| Host with Default USB power, including USB-A to USB-C | Target ports stay off. Connect a charging supply.                      |
| USB-C host advertising 1.5 A                          | 5 V, up to 550 mA shared                                               |
| USB-C host advertising 3 A                            | 5 V, up to 1890 mA shared                                              |
| Charging supply                                       | 5, 9, 15 or 20 V, up to 3 A per port, within the supply's power budget |

On host power, use charged devices. The hub offers 5 V at 0 mA over PD to signal `No charging`. USB peripherals and devices in recovery can still draw current. Connect a charging supply if the host enforces the USB 2 suspend-current limit. See the [mainboard versions](versions.md) for per-port limits and current measurements.

An amber light means the port is waiting for power. If the devices reach the shared host limit, the newest port switches off first. Ports running a restore go last. Disconnect some devices or connect a charging supply. Otherwise the hub retries one port at a time once the rail recovers and host-powered restores finish.

With a charging supply, the hub requests the highest-power fixed profile up to 20 V. A 9 or 12 V supply offers targets 5 or 9 V. A 20 V supply adds 15 and 20 V. The hub shares the power left after board and cable losses and reserves 35 W for a powered [CM5 carrier](../cm5/README.md).

A new device can wait a few seconds for its 5 V, 900 mA starting allowance. Devices without a PD contract can draw up to 3 A at 5 V when power allows. If a flat Lightning device starts at a lower current, cycle its port once more power is free.

When you connect the supply, idle ports switch feeds at 5 V and offer charging on the existing attachment. Some devices briefly disconnect and reconnect. Devices preparing or running a restore or revive on host power keep that feed while it remains available. If available power falls, active restores take priority while their contracts fit.

A protection trip shuts off the affected port. Unplug the target, or run `iasis port power on 1` to retry port 1. A port also shuts off after 3 negotiation or voltage failures in 30 seconds. Changing supply can clear that lockout.

## Fabrication

Check and export the current board from the repository root. [Board tools setup](../../tools/README.md#setup).

```sh
mise run //hardware/boards/iasis:lint
mise run //hardware/boards/iasis:fab
```

The Gerbers, bill of materials and pick-and-place files are in `build/boards/iasis/`.

### JLCPCB Order (Economic)

| Setting            | Value                                         |
| ------------------ | --------------------------------------------- |
| Board              | 6 layers, 133 × 102 mm                        |
| Thickness          | 1.6 mm (finished stackup 1.54 mm)             |
| Stackup            | `JLC06161H-3313`                              |
| Surface Finish     | ENIG                                          |
| Solder Mask Colour | As available for Economic PCBA and ENIG       |
| Via Covering       | Epoxy filled and capped                       |
| Minimum Via Hole   | 0.3 mm                                        |
| Impedance Control  | None                                          |
| PCB Mark           | Remove mark                                   |
| Assembly           | Economic PCBA, top side, JLCPCB tooling holes |
| Parts              | Customer-selected                             |

After assembly, [install IasisOS](../../../crates/firmware/README.md) through the host port and fit the [printed case](../../case/README.md).
