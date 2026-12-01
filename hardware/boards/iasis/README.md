# Iasis Mainboard

The mainboard uses a Microchip USB7206C for the 5-port USB-C hub and an RP2354 for per-port power control and USB PD signalling. It has a separate USB-C charging input and a side connector for the optional [CM5 carrier](../cm5/README.md).

<img src="../../renders/mainboard.webp" alt="Iasis mainboard" width="520">

## Controls

The dot on the case marks port 1. Tap the button to cycle through **All** and each occupied port. Unselected port lights dim. If you unplug a selected device, its port stays selected for 30 seconds so you can swap devices.

Hold the button to choose an action. The first available action appears after 0.5 seconds, then the next every 1.5 seconds. Release on the colour you want. Only ports that can take that action stay bright, apart from faults, which always stay red.

| Status Light While Held | Release To                                                             |
| ----------------------- | ---------------------------------------------------------------------- |
| Blue                    | Put the selected devices in DFU. Their data stays intact.              |
| Amber                   | Reboot the selected devices.                                           |
| Purple                  | Ask the host to prepare the selected devices for an erase and restore. |
| Back to green or white  | Cancel.                                                                |

DFU and reboot work without a host or screen. A Mac can accept a reboot on sockets other than its DFU port. Restore needs the host agent. It can also prepare a paired iPhone or iPad through recovery, including over Lightning. [Host software](../../../apps/README.md).

When preparation finishes, the status light blinks purple. **Hold for 3 seconds to erase the prepared devices.** Tap to cancel. If the 20-second confirmation window expires, select Restore again.

At rest, the status light is green when the host agent is connected and white when the hub is on its own. Red means a charging input or controller bus fault. It can flash red briefly as the power supply disconnects.

| Port Light     | Meaning                                                             |
| -------------- | ------------------------------------------------------------------- |
| Off            | Empty, disabled or identifying a device                             |
| Green          | Device ready for an action, or restore complete                     |
| White          | Device connected without an available action. It can still use USB. |
| Pulsing Blue   | DFU requested, awaiting confirmation                                |
| Steady Blue    | Host sees the device in DFU or recovery                             |
| Pulsing Amber  | Reboot requested                                                    |
| Dim Amber      | Device waiting for power                                            |
| Pulsing Purple | Downloading an image, preparing a device or restoring               |
| Red            | Port fault or failed restore                                        |

Some cables keep the light white after you unplug the device. Check `iasis ports` for what the host sees. Set all 6 lights with `iasis brightness 35` (10–100%, default 50%). The hub remembers the setting.

### Screen

<img src="../../../crates/firmware/screen.svg" alt="Annotated hub screen" width="560">

Tap to select a port and read its power contract or restore progress. The screen shows measured port voltage and the current and watts agreed with the device. With **All** selected, a time estimate appears when the host can predict when the last device will finish.

| Port Label                 | Meaning                                                                                         |
| -------------------------- | ----------------------------------------------------------------------------------------------- |
| `ATCH`, `USB`, `PD`, `RDY` | Powered attachment, USB device, power contract, or device ready for an action                   |
| `DFU?`, `DFU`, `REC`       | DFU requested, DFU confirmed by the host, or recovery                                           |
| `IMG`, `PREP`, `RUN`       | Downloading an image, preparing the device, or installing                                       |
| `DONE`, `FAIL`, `UNKN`     | Restore completed, failed, or the host stopped reporting. Check the host for an unknown result. |

## Power

For charging, connect a USB-C PD supply with a fixed 9, 12, 15 or 20 V profile to the power input. Leave it connected throughout a restore. Unplugging it cuts power to every port using that supply, even at 5 V.

| Supply                                                | Power Available to Targets                                             |
| ----------------------------------------------------- | ---------------------------------------------------------------------- |
| Host with Default USB power, including USB-A to USB-C | Target ports stay off. Connect a charging supply.                      |
| USB-C host advertising 1.5 A                          | 5 V, up to 550 mA shared                                               |
| USB-C host advertising 3 A                            | 5 V, up to 1890 mA shared                                              |
| Charging supply                                       | 5, 9, 15 or 20 V, up to 3 A per port, within the supply's power budget |

On host power, use charged devices. The hub offers 5 V at 0 mA over PD to signal `No charging`. USB peripherals and devices in recovery can still draw current. Each port has a nominal 0.51 A limit and can trip below 500 mA. Rev A exceeds the USB 2 suspend-current limit on host power. Connect a charging supply if the host enforces it.

A dim amber light means the port is waiting for power. If the devices reach the shared host limit, the newest port switches off first. Ports running a restore go last. Disconnect some devices or connect a charging supply. Otherwise the hub retries one port at a time once the rail recovers and host-powered restores finish.

With a charging supply, the hub requests the highest-power fixed profile up to 20 V. A 9 or 12 V supply offers targets 5 or 9 V. A 20 V supply adds 15 and 20 V. The hub shares the power left after board and cable losses and reserves 35 W for a powered [CM5 carrier](../cm5/README.md).

A new device can wait a few seconds for its 5 V, 900 mA starting allowance. Devices without a PD contract can draw up to 3 A at 5 V when power allows. If a flat Lightning device starts at a lower current, cycle its port once more power is free.

Connecting the supply moves devices onto charging power as capacity allows. Devices already preparing or running a restore or revive on host power stay there until the job ends. If available power falls, active restores take priority while their contracts fit.

A protection trip shuts off the affected port. Unplug the target, or run `iasis power 1 on` to retry port 1. A port also shuts off after 3 negotiation or voltage failures in 30 seconds. Changing supply can clear that lockout.

## Fabrication

For Rev A (1.0.0), use the **HubPD** assembly files for charging and CM5 support. The **Hub** assembly runs on host power alone. Both sets are in the [Rev A release](https://github.com/hydazz/iasis/releases/tag/iasis-rev-a).

Open `iasis.kicad_pro` to edit the board in KiCad. To export order files, follow the [board tools setup](../../tools/README.md#setup) and run these commands from the repository root.

```sh
mise run //hardware/boards/iasis:lint
mise run //hardware/boards/iasis:fab
```

For a board exported from the current source, upload `build/boards/iasis/gerbers.zip` and one of these assembly pairs:

| Build   | Assembly Files                   | Parts Fitted                                           |
| ------- | -------------------------------- | ------------------------------------------------------ |
| Default | `bom.csv`, `cpl.csv`             | All parts, including the CM5 socket and its power feed |
| NoCM5   | `bom-NoCM5.csv`, `cpl-NoCM5.csv` | Omits the CM5 socket and feed                          |

### JLCPCB Order

| Setting              | Value                                         |
| -------------------- | --------------------------------------------- |
| Board                | 6 layers, 133 × 102 mm                        |
| Thickness            | 1.6 mm (finished stackup 1.54 mm)             |
| Stackup              | `JLC06161H-3313`                              |
| Solder Mask / Finish | Green / ENIG                                  |
| Via Covering         | Epoxy filled and capped                       |
| Minimum Via Hole     | 0.3 mm                                        |
| Impedance Control    | No requirement                                |
| PCB Mark             | Remove mark                                   |
| Assembly             | Economic PCBA, top side, JLCPCB tooling holes |
| Parts                | Customer-selected                             |

Keep the specified stackup for the USB pairs. Green, ENIG and 1.6 mm qualify this 6-layer board for [Economic assembly](https://jlcpcb.com/capabilities/pcb-assembly-capabilities).

1. Select the USB-C connector rows (`J401` through `J901` and `J1001`). JLCPCB can leave them unchecked.
2. Check part matches, stock and Economic eligibility. Change unsuitable parts in the schematic and export again.
3. In **Component Placements**, check polarity and socket orientation. If **Align** moves a part off its pads, fix its [placement correction](../../tools/README.md#placement-corrections) and export again.
4. Enable **Confirm Parts Placement** and disable automatic confirmation.

After assembly, [install IasisOS](../../../crates/firmware/README.md) through the host port and fit the [printed case](../../case/README.md).
