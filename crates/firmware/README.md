# IasisOS

IasisOS runs on the hub's RP2354. It supplies power to the target ports and sends Apple DFU and reboot commands over USB-C. Restore data goes directly through the USB hub. See the [hub controls](../../hardware/boards/iasis/README.md#controls) for the button, lights and screen.

Run `iasis hub show <hub-serial>` to see the hardware and IasisOS versions. The same firmware runs with or without a display. IasisOS reads the hardware ID from the RP2354's one-time programmable memory (OTP) before enabling the ports. Erasing flash preserves the ID.

## Build & Update

Run `iasis --version` to see which IasisOS image ships with Iasis. The agent and hub can run different releases as long as their [USB protocol](../protocol/README.md#open-a-hub) matches. If the protocols differ, install the bundled image even when it's older. If the image doesn't support the board, update Iasis.

Run these commands from the repository root to build the firmware, CLI and host agent.

```sh
mise install
mise run host:build
```

Start the matching [host agent](../iasis/README.md) and run `target/release/iasis hub list` to find the hub serial. An update cuts power to all 5 target ports. Finish any restore or revive before updating.

```sh
target/release/iasis hub update <hub-serial>
```

If the hub already runs this image or a newer compatible release, the agent leaves it running. Otherwise it restarts the RP2354 in its boot ROM, checks its chip ID, hardware ID and internal USB port, writes the bundled image and reads it back before restarting the hub. The hub keeps its name and brightness.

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

For supply requirements, limits and recovery after a trip, see [hub power](../../hardware/boards/iasis/README.md#power). IasisOS enables the ports at startup. A port reserves power when a target attaches.

On an ordinary disconnect the port keeps default Rp on both CC pins while VBUS discharges. A dual-role device can see the source again before the converter is ready. The port still waits for vSafe0V, debounces Rd and checks it again before applying power. Disabling the port, recovering from a fault or interrupting cable discovery removes Rp and VCONN.

After a confirmed Mac erase with **Shut Down**, the hub waits for the Mac to open CC. It discharges VBUS and monitors the same CC line with Rp. A full second of open CC with VBUS low and fault inputs clear returns the port to normal attachment detection. This lets the Mac reset its USB-C controller without reconnecting power. An explicit port power command overrides the hold. Restarting the hub clears it.

On host power, IasisOS reserves 650 mA for the board before programming the shared target current limit. A valid host CC reading lasts 50 ms. A separate timer cuts the port switches if the allowance expires while I²C is busy. The 5 V / 0 mA PD offer lets the hub exchange Apple commands with a charged target.

If the shared host rail stays below 4.4 V for 20 ms under current limiting, the hub switches off the newest port first. Ports running a restore go last. A port below 3.67 V, or low while the rail is healthy, can still fault.

After 1 second on a stable rail, the hub retries 1 waiting port. It pauses retries during a host-powered restore. If the rail overloads within 30 seconds of a retry, the interval increases to 30 seconds for the rest of that shortage. Unplugging a device or cycling its port clears its wait. Changing supplies clears the wait on all ports.

When a charger is connected, an idle port on the 5 V presence feed starts its isolated converter at 5 V, switches feeds, then advertises its charging profiles. A target that loses USB during the switch can reconnect. A port preparing or running a restore keeps its presence feed until the operation ends, provided the host allowance holds.

On external power, each port reserves the greater of its largest outstanding offer and the contract still in force. Some targets take time to reduce their draw. For a current reduction at the same voltage, the hub keeps the old limit for 500 ms and releases the difference only after verifying the new limit.

When a target attaches through a cable whose unused CC line shows Ra, the port powers the cable's marker from VCONN and sends Discover Identity over SOP′ before its first offer. A cable that answers with a 5 A rating and carries VBUS raises that attachment's 20 V offer from 3 A to 4 A. An unmarked, silent or 3 A cable keeps 3 A on every rail. VCONN is off again before PD starts, and the next attachment asks again.

An empty port reserves no power. A new target starts as soon as the pool can fund at least 900 mA at 5 V. Before turning on VBUS, the port advertises the highest funded current through Rp (900 mA, 1.5 A or 3 A) and sets the converter limit to match.

A powered target without a PD contract keeps its Type-C allowance when others arrive. Rp can change while VBUS stays on: it rises when more power becomes available and falls when you limit the port. The hub keeps the old converter limit for 500 ms after lowering Rp. A target that still draws more can trip the port. A later arrival waits if existing reservations leave too little power to start. The first PD offer must cover the advertised Type-C current. The hub keeps sending offers so a slow PD target can negotiate without a power cycle.

After funding starts and protected contracts, the allocator favours [priority ports](../iasis/README.md#port-power) up to their targets while they want more, then divides spare power equally among ports that can use it. A limit caps connector watts independently at each voltage. Cycling power opens the switch and releases CC while carrying the funded share into the next start. If input power falls during the break, live contracts take precedence.

The allocator keeps outstanding offers funded during renegotiation. Several targets dropping voltage together can drive the power input above its limit. The hub waits 200 ms between updates to existing PD offers. Accepting a new or changed contract on any port restarts that wait. Initial offers and replies to target requests don't wait. A port raises its offer only after the extra capacity holds.

If a new port still needs power after the connector check, it shows amber unless other targets have already agreed to free enough power for it. In that case it shows normal startup while their limits change.

A port running a restore keeps its supply path. On external power it keeps its contract and advertised profiles while the input covers the contract. The hub rejects a request that would change the restore voltage or exceed the current budget. If the supply shrinks, the allocator keeps the smallest restore contracts first, then the smallest remaining loads. Other targets start again when their 5 V allowance fits.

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

`iasis hub show -v --watch` shows port faults and temperatures. The firmware samples temperatures once a second. A thermistor reads the board beside the part it's named after, and the part itself runs hotter. [`hardware.rs`](src/hardware.rs) places them for each board. The RP2354 die reading uses the nominal 3.3 V ADC reference and is uncalibrated.

An I²C transaction times out after 20 ms. IasisOS resets the mux and I²C controller and isolates the affected branch until reboot. A timeout on channel 7 affects both the screen and charging-input controller. An unrecoverable root fault cuts target power and leaves USB diagnostics available.

The hub logs PD traffic, attachment changes, power faults and USB events. Read it with [request 9](../protocol/README.md#read-the-log) or [save a diagnostic report](../iasis/README.md#save-a-diagnostic-report).

A port fault, CC disconnect or loss of external power can trigger a capture of up to 128 timestamped VBUS samples, including 32 after the event. Each input or port can trigger once every 5 seconds. After a USB reset, disconnect or suspend, the hub also reads the USB7206C registers and logs the delay between the event and the read.

Each port and the hub have separate log allowances of 128 entries, replenished at 16 per second. The firmware counts dropped entries. Errors bypass the allowance.

Restarting clears the log. The next boot records the reset cause when available. A panic records the source file and line. A HardFault records the fault status and address. Use the ELF from the recorded build to look up the address. A watchdog reset gives no location, and a RESET button press can look like power-on.
