# IasisOS

IasisOS runs on the hub's RP2354. It supplies power to the target ports and sends Apple DFU and restart commands over USB-C. Restore data goes directly through the USB hub. See the [hub controls](../../hardware/boards/iasis/README.md#controls) for the button, lights and screen.

Run `iasis hub show <hub-serial>` to see the hardware and IasisOS versions. The same firmware runs with or without a display. IasisOS reads the hardware ID from the RP2354's one-time programmable memory (OTP) before enabling the ports. Erasing flash preserves the ID.

## Build & Update

Run `iasis --version` to see which IasisOS image ships with Iasis. The agent and hub can run different releases as long as their [USB protocol](../protocol/README.md#open-a-hub) matches. If the protocols differ, install the bundled image even when it's older. If the image doesn't support the board, update Iasis.

Run these commands from the repository root to build the firmware, CLI and host agent.

```sh
mise install
mise run host:build
```

Start the matching [agent](../iasis/README.md) and use `target/release/iasis hub list` to find the hub serial. Finish transfers and jobs on this hub and any downstream hubs before updating. The restart interrupts USB and power on all 5 ports, then applies the [startup policies](#power-allocation).

```sh
target/release/iasis hub update <hub-serial>
```

If the hub already runs this image or a newer compatible release, the agent leaves it running. Otherwise it restarts the RP2354 in its boot ROM, checks its chip ID, hardware ID and internal USB port, writes the bundled image and reads it back before restarting the hub.

To build just the firmware, run `mise run firmware:build`. It produces `target/thumbv8m.main-none-eabihf/release/IasisOS.uf2`. To install a particular image, use `iasis hub update <hub-serial> --file path/to/IasisOS.uf2`. This allows reinstalls, downgrades and other protocol versions. If the image lists supported boards, the hub must be among them.

After changing the display, run `mise run firmware:screen` to redraw [its diagram](screen.svg).

## Recover a Hub

Keep the hub powered and connect its external host port to the computer. Run `iasis hub list`. If the hub appears after an interrupted update, use `--file` to reinstall the image even if the version matches. The build ID alone can't confirm that the whole image was written.

A provisioned RP2354 with blank flash starts in its boot ROM. An interrupted update can also leave it there. The app and `iasis hub list` won't show it. If you see USB device `2e8a:000f` on the hub's internal port 6, leave the lid closed and run `iasis hub update <hub-serial>` with that device's 16-digit hexadecimal serial number.

The updater reads the hardware ID from OTP before erasing flash. A missing or invalid ID prevents installation. If the hub returns to the boot ROM after a verified update, check that the image supports the board.

If the hub appears in neither mode, check the power and host cable, then enter the boot ROM manually.

1. Open the lid and hold BOOTSEL.
2. Press and release RESET. Hold BOOTSEL for another 2 seconds, then release it.
3. Run `iasis hub update <hub-serial>` and check the running version with `iasis hub list`.

RESET restarts the USB hub and cuts CM5 power. The CM5 service port cannot power the hub. For RP2354 recovery over SWD, use the connection listed for your [hardware version](../../hardware/boards/iasis/versions.md).

## Power Allocation

At startup, IasisOS enables all ports with the [boot preset](../protocol/README.md#store-presets) or, by default, Automatic. This also applies after firmware updates. A manual supply in the boot preset starts as soon as the input can power it, even without a host. USB ports reserve power when a device attaches. See [hub power](../../hardware/boards/iasis/README.md#power) for supply requirements, limits and fault recovery.

On an ordinary disconnect the port keeps default Rp on both CC pins while VBUS discharges. A dual-role device can see the source again before the converter is ready. The port still waits for vSafe0V, debounces Rd and checks it again before applying power. Disabling the port, recovering from a fault or interrupting cable discovery removes Rp and VCONN.

After a confirmed Mac erase with **Shut Down**, the hub waits for the Mac to open CC. It discharges VBUS and monitors the same CC line with Rp. A full second of open CC with VBUS low and fault inputs clear returns the port to normal attachment detection. This lets the Mac reset its USB-C controller without reconnecting power. An explicit port power command overrides the hold. Selecting a manual supply during the hold leaves the port off. Restarting the hub clears it.

On host power, IasisOS reserves 650 mA for the board before programming the shared target current limit. A valid host CC reading lasts 50 ms. A separate timer cuts the port switches if the allowance expires while I²C is busy. A host-fed connection can stay powered down to 4.4 V. PD startup requires vSafe5V (4.75-5.5 V). The 5 V / 0 mA offer allows Apple commands with a charged target without promising charging current.

If the shared host rail stays below 4.4 V for 20 ms under current limiting, the hub switches off the newest port first. Ports running a restore go last. A port below 3.67 V, or low while the rail is healthy, can still fault.

After 1 second on a stable rail, the hub retries 1 waiting port. It pauses retries during a host-powered restore. If the rail overloads within 30 seconds of a retry, the interval increases to 30 seconds for the rest of that shortage. Unplugging a device or cycling its port clears its wait. Changing supplies clears the wait on all ports.

On connecting PD IN, an idle port starts its isolated converter at 5 V, switches feeds, then advertises charging profiles. [The transition can break USB transfers](../../hardware/boards/iasis/README.md#usb-devices-can-disconnect-when-switching-to-pd-in). A port preparing or running a restore keeps its host feed while the allowance holds.

On external power, each port reserves the greater of its largest outstanding offer and the contract still in force. Some targets take time to reduce their draw. For a current reduction at the same voltage, the hub keeps the old limit for 500 ms and releases the difference only after verifying the new limit.

On Ra, the port supplies VCONN and sends Discover Identity over SOP' before its first offer. Rev A removes VCONN after discovery. Cables requiring continued VCONN are unsupported, including active cables. Only a passive 5 A marker reporting that it can lose VCONN can raise the 20 V ceiling to 4 A. Otherwise the ceiling stays at 3 A.

Empty USB ports reserve no power. Each new attachment starts at the highest funded USB-C current (default, 1.5 A or 3 A). Before granting [Priority](../iasis/README.md#port-power), the hub budgets 5 V at 1.5 A for each attached USB port when the group can support it. An explicit Limit still caps connector watts at every voltage. The allocator divides the remaining budget among ports that can use it.

To make room for another device, the hub renegotiates PD or changes Rp with VBUS on. After lowering Rp it keeps the previous converter limit and reservation for 500 ms. A device that ignores the change can trip the port. The first 5 V PDO covers the current still advertised on CC. Discovery continues for a slow PD target.

Rev A uses managed admission. If the supply, other commitments or a lower Limit prevent 1.5 A on every port, a port can start at the USB default (budgeted at 900 mA) or wait. This departs from the independent 1.5 A minimum for shared charging in USB Type-C 2.5 sections 4.8.6.1 and 4.8.6.4. An installation holds its contract and voltage. A request from an older, larger offer can be refused if it no longer fits.

Cycling power opens the switch and releases CC while carrying the funded share into the next start. If input power falls during the break, live contracts take precedence.

The PD 2.0 source computes the port power rating from the rails it can fund together under the source power rules. An optional higher voltage can't raise that rating.

A received Hard Reset takes priority over a simultaneous transmit result. Only the controller's retry failure means GoodCRC was missed after all attempts. If an SOP transmit result hasn't been serviced in 20 ms, the driver reads the latched status once before faulting. An incoming Request that displaces an unsent offer uses the previous list.

Several targets dropping voltage together can raise the input above its limit. Voluntary PD offers are spaced by 200 ms across ports. A contract transition restarts that interval. A separate 200 ms quiet interval on the port avoids interfering with a target's requests. Initial offers and replies to requests don't wait for the shared timer. Changing a live supply needs no PD exchange on that port.

If a new port still needs power after the connector check, it shows amber unless other targets have already agreed to free enough power for it. In that case it shows normal startup while their limits change.

The allocator protects work requiring continuous power and manual supplies before ordinary ports. If the budget shrinks, smaller commitments fit first within each group. A protected USB port can retain its current contract while refusing a new voltage or an unaffordable request. A smaller shared host allowance can free power for protected converter outputs.

### Short Circuits

The switch between a port's converter and its connector can't stay closed below about 3.5 V. Into a short it opens and closes thousands of times a second, heating its MOSFETs, and the converter never reports a fault. A 1 kHz timer interrupt reads VBUS on every port that is on external power. 3 readings below 3.5 V open the switch from the interrupt, without waiting for I²C, the port's own task or the rest of the main loop. A reading at or above 3.5 V cancels 1 low reading. That takes 2 to 3 ms from the collapse. A failed reading counts as low. Readings taken while the power input is below 7 V don't count, and an input that returns gives each port the starting allowance.

A newly closed switch has 10 ms for its output to pass 3.5 V. Each gain of 0.5 V within 10 ms renews the allowance, so a capacitor charging through the current limit can take up to 70 ms.

The port then shows **Short circuit** and stays off until the target is unplugged or the port is switched on again. It isn't retried, and neither is any other fault that ends a port while its output reads low. A held port counts as unplugged once CC has been open for 1 s, because a Mac that loses VBUS opens CC for about 400 ms without being unplugged. If the interrupt is held off for 5 ms or more while a port is charging, the log says for how long.

### Manual Supplies

A manual supply reserves its setpoint plus estimated losses. The USB starting allowance doesn't apply. Disabling the port releases the reservation and keeps the setting. If input power falls too far while a supply is running, the output stays off until explicitly enabled.

To fund a new or larger output, the hub can reduce USB offers and renegotiate existing contracts. Each old commitment stays funded until the change takes effect. For a group change the hub counts the higher of each port's old and new costs. It applies the setting to the whole group only when it can cover the total.

The agent retries for up to 2 s during redistribution. The request for capacity expires after 500 ms without a retry. It can't turn on the output by itself.

The output switch closes only after a fresh safe-zero check and a final check of the requested setting and funding. The [short-circuit check](#short-circuits) covers the initial rise and any later fall below 3.5 V, even across edits. A discharged capacitor connected to a live output can hold it below 3.5 V for long enough to open the switch, mostly at low current limits. Switching the output on with the load attached gives it the starting allowance. A downward voltage step allows the old upper voltage bound for up to 20 ms. The current limit is programmed. Only voltage is measured.

## Board Connections

| Function                   | Connection                                          |
| -------------------------- | --------------------------------------------------- |
| Management USB             | USB7206C internal USB 2 port 6                      |
| Root I²C, 400 kHz          | GPIO24 SDA, GPIO25 SCL                              |
| TCA6408A Expander          | Address `0x20`, reset on GPIO32                     |
| TCA9548A Mux               | Address `0x70`, reset on GPIO1 gated by board reset |
| Target FUSB302 Controllers | Mux channels 0–4, address `0x22`                    |
| Host FUSB302 Controller    | Mux channel 5, address `0x22`                       |
| USB Hub                    | Mux channel 6, address `0x2d`                       |
| CH224Q Power Input         | Mux channel 7, address `0x22`                       |
| Optional Screen            | Mux channel 7, address `0x3d` or `0x3c`             |
| Port 1–5 VBUS Sense        | GPIO40, 41, 42, 43 and 45                           |
| Input Bus Sense            | GPIO44                                              |
| Thermistors A and B        | GPIO47 and GPIO46                                   |
| Button and LEDs            | GPIO21 and GPIO20                                   |

The USB hub and RP2354 share an external core supply. IasisOS puts the internal regulator in high impedance and avoids POWMAN deep sleep. On a planned update it retains CM5 power, host selection, hub-run state and host orientation through the boot ROM. At startup it restores the retained pins before releasing isolation, then resets the hub to enable its I²C interface.

The [linker script](memory.x) uses Embassy's Apache-2.0 [RP235x layout](https://github.com/embassy-rs/embassy/blob/main/examples/rp235x/memory.x).

## Diagnostics

`iasis hub show -v --watch` shows port faults and temperatures. The firmware samples temperatures at 1 Hz. A thermistor reads the board beside the part it's named after, and the part itself runs hotter. [`hardware.rs`](src/hardware.rs) places them for each board. The RP2354 die reading uses the nominal 3.3 V ADC reference and is uncalibrated.

Sending a PD message takes the I²C bus ahead of reading one, and both go ahead of everything else, because a Request needs an answer within 15 ms. Other work that has waited 20 ms goes first. An I²C transaction times out after 20 ms. IasisOS resets the mux and I²C controller and isolates the affected branch until restart. A timeout on channel 7 affects both the screen and the controller for the power input. An unrecoverable root fault cuts target power and leaves USB diagnostics available.

The hub logs PD traffic, attachment changes, power faults and USB events. Read it with [request 9](../protocol/README.md#read-the-log) or [save a diagnostic report](../iasis/README.md#save-a-diagnostic-report).

A port fault, CC disconnect or loss of external power can trigger a capture of up to 128 timestamped VBUS samples, including 32 after the event. Each input or port can trigger once every 5 seconds. After a USB reset, disconnect or suspend, the hub also reads the USB7206C registers and logs the delay between the event and the read.

Each port and the hub have separate log allowances of 128 entries, replenished at 16 per second. The firmware counts dropped entries. Errors bypass the allowance.

Restarting clears the log. The next boot records the reset cause when available. A panic records the source file and line. A HardFault records the fault status and address. Use the ELF from the recorded build to look up the address. A watchdog reset gives no location, and a RESET button press can look like power-on.
