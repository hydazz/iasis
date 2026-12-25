# Hub

The board uses a Microchip USB7206C for the 5-port USB-C hub and an RP2354 for per-port power control and USB PD signalling. It has a separate USB-C power input and a side connector for the optional [CM5 carrier](../cm5/README.md).

<img src="../../renders/board.webp" alt="Iasis board" width="520">

## Controls

The dot on the case marks port 1. Tap the button to cycle through **All** and each occupied port. Unselected port lights dim.

Hold to open Actions. Tap to highlight the next action, or tap past the last one to return to your port selection. Hold to run the highlighted action. Only ports that can take that action stay bright. Faults always stay red.

| Status Light | Action                                                     |
| ------------ | ---------------------------------------------------------- |
| Blue         | Enter DFU on the selected devices.                         |
| Amber        | Reboot the selected devices.                               |
| Purple       | Ask the host to identify the selected devices for restore. |

DFU and reboot work without a host or screen. A Mac can also accept a reboot outside its DFU port. Restore requires the [host agent](../../../apps/README.md), which can use recovery for paired mobile devices, including over Lightning.

Restore may restart a device into DFU or recovery during identification. If preparation fails, check the Iasis app for the reason. When the status light blinks purple, the screen shows the identified count. **Hold for 3 seconds to erase and restore, or tap to cancel.** Confirmation follows the identified devices if they move ports. The host skips absent devices and replacements.

After 2 minutes without a press, the hub closes Actions and the erase prompt and returns to **All**.

At rest, the status light is green when the host agent is connected and white when the hub is on its own. Red means a fault at the power input or on the controller bus. It can flash red briefly as the power supply disconnects.

| Port Light     | Meaning                 |
| -------------- | ----------------------- |
| Off            | Empty or switched off   |
| White          | Device connected        |
| Green          | Ready for hub actions   |
| Pulsing White  | DFU or reboot requested |
| Amber          | Waiting for power       |
| Cyan           | Supplying power         |
| Purple         | Awaiting host report    |
| Pulsing Purple | Operation in progress   |
| Red            | Port fault              |

Leave the device connected while its port light is purple. After a brief green or red flash, the light shows readiness again. On a screenless hub, check the app or `iasis status` for the result.

Some cables keep the light white after you unplug the device. Check `iasis port show` for what the host sees. Set all 6 lights with `iasis hub brightness 35` (10–100%, default 50%). The hub remembers the setting.

### Screen

<img src="../../../crates/firmware/screen.svg" alt="Annotated hub screen" width="560">

Tap to select a port and read its current step, instruction or result. When there is no job, a powered port shows the agreed voltage, current and power. With **All** selected, the screen shows the power reserved for ports against the budget. During installation it shows the time remaining instead.

The screen turns off after 2 minutes idle, unless an operation is running. A press, attaching or removing a device, a job changing stage, a fault, or connecting or disconnecting the host or power supply wakes it. The press that wakes it does nothing else. The lights keep showing each port's state.

| Port Label     | Meaning                               |
| -------------- | ------------------------------------- |
| `--`, `OFF`    | Empty or switched off                 |
| `CONN`, `RDY`  | Connected or ready for a hub action   |
| `BUSY`, `WAIT` | Action requested or waiting for power |
| `PSU`          | Supplying a set voltage               |
| `DFU`, `REC`   | DFU or recovery confirmed by the host |
| `REST`         | Restore or revive in progress         |
| `SET`          | Setup in progress                     |
| `USER`         | Action needed on the device           |
| `HOLD`         | Awaiting host report                  |
| `DONE`         | Operation complete                    |
| `UNKN`         | Outcome unconfirmed                   |
| `FAIL`         | Port fault or failed operation        |

## Power

For external power, connect a USB-C PD power supply with a fixed 9, 12, 15 or 20 V profile to the power input. Leave it connected throughout a restore. Unplugging it cuts power to every port using that supply, even at 5 V.

Check the host allowance and shared current limit with `iasis hub show -v`. The same USB-C host can advertise different currents on different connections.

| Supply                                      | Power Available to Targets                                                                          | Preflight for Batches With Lightning Devices   |
| ------------------------------------------- | --------------------------------------------------------------------------------------------------- | ---------------------------------------------- |
| Default USB power, including USB-A to USB-C | Target ports stay off                                                                               | Connect external power                         |
| USB-C host advertising 1.5 A                | 5 V, up to 550 mA shared                                                                            | 1 Lightning and at most 1 USB-C mobile device  |
| USB-C host advertising 3 A                  | 5 V, up to 1890 mA shared                                                                           | Up to 4 Lightning devices                      |
| External power                              | 5, 9, 15 or 20 V within the supply's budget, up to 3 A per port, or 4 A at 20 V through a 5 A cable | No Lightning limit on externally powered ports |

On host power, use charged devices. The hub offers 5 V at 0 mA over PD to signal `No charging`. USB peripherals and devices in recovery can still draw current. See the [per-port current limit](versions.md).

Entering recovery can trip the host power limit before installation starts. For **Restore** and **Revive**, Iasis counts mobile devices on host power that are selected, already restoring or in recovery or DFU. Macs don't count. If some ports stay on host power after you connect external power, the host limit still applies to those ports. Before starting another batch, wait for the first devices to finish and leave recovery.

On a 1.5 A host, even a single Lightning iPad can lose port power as it restarts after a successful restore. Leave it connected so the hub can restore port power. If you use **Advance Setup After Erase**, connect external power before starting the restore to avoid a disconnect during setup.

USB-C-only batches have no count limit in preflight. We recommend external power for 5 USB-C iPads on a 1.5 A host.

An amber light means the port is waiting for power. If the devices reach the shared host limit, the newest port switches off first. Ports running a restore go last. Disconnect some devices or connect external power. Otherwise the hub retries one port at a time once the rail recovers and host-powered restores finish.

With external power, the hub requests the highest-power fixed profile up to 20 V. A 9 or 12 V supply offers targets 5 or 9 V. A 20 V supply adds 15 and 20 V. Through a cable marked for 5 A, one port can take up to 4 A at 20 V. That needs a 20 V supply of at least 4.5 A (90 W) with little else connected. Any other cable keeps 3 A. The hub shares the power left after board and cable losses and reserves 35 W for a powered [CM5 carrier](../cm5/README.md).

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
