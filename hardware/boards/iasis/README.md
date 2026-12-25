# Hub

The board uses a Microchip USB7206C for the 5-port USB-C hub and an RP2354 for per-port power control and USB PD signalling. It has a separate USB-C power input and a side connector for the optional [CM5 carrier](../cm5/README.md).

<img src="../../renders/board.webp" alt="Iasis board" width="520">

## Controls

The dot on the case marks port 1. Tap the button to cycle through **All** and each occupied port. Unselected port lights dim.

Hold to open Actions. Tap to highlight the next action, or tap past the last one to return to your port selection. Hold to run the highlighted action. Only ports that can take that action stay bright. Faults always stay red.

| Status Light | Action                                                     |
| ------------ | ---------------------------------------------------------- |
| Blue         | Enter DFU on the selected devices.                         |
| Amber        | Restart the selected devices.                              |
| Purple       | Ask the host to identify the selected devices for restore. |

DFU and restart work without a host or screen. A Mac can also accept a restart outside its DFU port. Restore requires the [host agent](../../../apps/README.md), which can use recovery for paired mobile devices, including over Lightning.

Restore may restart a device into DFU or recovery during identification. If preparation fails, check the app for the reason. When the status light blinks purple, the screen shows the identified count. **Hold for 3 seconds to erase and restore, or tap to cancel.** Confirmation follows the identified devices if they move ports. The host skips absent devices and replacements.

After 2 minutes without a press, the hub closes Actions and the erase prompt and returns to **All**.

At rest, the status light is green when the host agent is connected and white when the hub is on its own. Red means a fault at the power input or on the controller bus. It can flash red briefly as the power supply disconnects.

| Port Light     | Meaning                  |
| -------------- | ------------------------ |
| Off            | Empty or switched off    |
| White          | Device connected         |
| Green          | Ready for hub actions    |
| Pulsing White  | DFU or restart requested |
| Amber          | Waiting for power        |
| Cyan           | Supplying power          |
| Purple         | Awaiting host report     |
| Pulsing Purple | Operation in progress    |
| Pulsing Amber  | Job needs attention      |
| Red            | Port fault               |

Leave the device connected while its port light is purple. A successful job flashes green. Pulsing amber means a device needs input or a job failed or ended without confirmation. Check the screen, app or `iasis status`. The light follows that job until it clears or the device is replaced. Opening Actions shows the eligible ports.

Some cables keep the light white after you unplug the device. Check `iasis port show` for what the host sees. Set all 6 lights with `iasis hub brightness 35` (10–100%, default 50%). The hub remembers the setting.

### Screen

<img src="../../../crates/firmware/screen.svg" alt="Annotated hub screen" width="560">

Tap to select a port and read its current step, instruction or result. Otherwise the screen shows the PD contract, advertised USB-C current, shared host supply or manual setpoint. With **All** selected, the screen shows the power reserved for ports against the budget. On host power it shows the voltage reaching the ports and the current limit they share. During installation it shows the time remaining instead.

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
| `SYNC`         | Awaiting host report                  |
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

With external power, the hub requests the highest-power supported fixed profile up to 20 V. At 9 or 12 V in, it can offer 5 and 9 V. At 15 or 20 V in, it can also offer 15 and 20 V. The actual offers depend on the budget, port policy and cable. A 20 V, 4 A output needs a supported passive cable marked for 5 A and enough input power, typically a 20 V, 4.5 A supply with little else connected. Other offers stop at 3 A. Use passive cables that do not need continuous VCONN.

The [CM5 carrier](../cm5/README.md) is unsupported. The hub leaves it off at cold start.

The hub shares power among attached devices. It can renegotiate a PD contract or adjust USB-C current without switching off the port. The hub aims for at least 1.5 A at 5 V per port. When power is scarce, a new device may start at the USB default or wait. A device without a PD contract can draw up to 3 A at 5 V when power allows. If a flat Lightning device starts at a lower current, cycle its port once more power is free. This behaviour falls short of the USB-C shared charging requirement to provide 5 V, 1.5 A on every charging port independently.

[Limit and Priority](../../../apps/README.md#port-power) apply to the external budget. On host power those policies stay set for the next external connection. A manual supply that loses sufficient input switches off and stays off.

### USB Devices Can Disconnect When Switching to PD IN

Eject mounted drives and finish transfers before connecting PD IN. Rev A automatically switches idle ports to the external supply at 5 V. The interruption can disconnect a USB device and break an open file, even if it reconnects immediately.

Ports preparing or running a restore or revive on host power keep that feed while it remains available. Removing PD IN interrupts every port using that supply, including those at 5 V.

### Recovery

A protection trip or a short circuit shuts off the affected port. Unplug the target, or run `iasis port on 1` to retry port 1. A port also shuts off after 3 negotiation or voltage failures in 30 seconds. Changing supply can clear that lockout.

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
