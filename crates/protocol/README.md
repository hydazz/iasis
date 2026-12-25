# Iasis USB Protocol

Host tools read hub status and control the target ports through the RP2354's USB management interface. The `iasis-protocol` crate supplies the [wire types and postcard codec](src/lib.rs) for both ends.

## Open a Hub

The management device uses the development IDs `1209:0001`. Its USB serial number is the RP2354 chip ID. Send vendor control transfers on endpoint 0 with recipient `Interface`, `wIndex = 0` and `wValue = VERSION`. Requests with a payload use a single postcard message of up to 3072 bytes, except for the log format below.

| Request                                         | Direction | Payload        |
| ----------------------------------------------- | --------- | -------------- |
| 1, get info                                     | IN        | `Info`         |
| 2, get status                                   | IN        | `Status`       |
| 3, enter bootloader                             | OUT       | Empty          |
| 4, command a port                               | OUT       | `PortCommand`  |
| 6, report targets                               | OUT       | `HostReport`   |
| 7, report identified devices or end the session | OUT       | `HostControl`  |
| 8, change a setting                             | OUT       | `Setting`      |
| 9, [read the log](#read-the-log)                | IN        | Log entries    |
| 10, [port power policy](#send-a-command)        | OUT / IN  | See below      |
| 11, [read the timeline](#read-the-timeline)     | IN        | `Timeline`     |
| 12, [change the presets](#store-presets)        | OUT       | `PresetChange` |

Read `Info` first. It gives the firmware version, its 20-byte GNU build ID, the hub name, the protocol version and the hardware ID. The hardware ID is an opaque `u16`. A host can update a hub even when it does not recognise the ID. Requests 1 and 3 accept any protocol version. Request 9 uses `wValue` for the log position. Append new `Info` fields at the end. Use `Info::decode` to read the known prefix. All other messages require an exact version match and consume the entire payload. A wire schema change updates `VERSION` automatically. Bump `REVISION` for a change of meaning, such as a change of units.

On macOS and Linux, reading `Info`, `Status` or the log requires no claim on interface 0. The same applies to holding a host session. Claim it for port commands, settings and updates.

## Read Status

Physical ports are numbered 1–5. Arrays follow connector order, and bit 0 in a port mask means port 1. A port's generation identifies the current USB-C attachment. It starts at a random value at boot, so a generation from before a hub restart doesn't match. Read it before sending a command or reporting a target.

A change of state advances `Status.revision`, a wrapping `u32`. One client can claim interface 1 for change notifications, usually the host that holds the session. Its interrupt IN endpoint `0x81` sends the latest revision as 4 little-endian bytes. Changes can coalesce. Read status after a notification and periodically for fresh measurements or a missed notification. Uptime, temperature readings, voltages, currents and upstream CC levels do not advance the revision.

The hub's `supply` is the preferred path for a new target. A port's `supply` is its actual path. `power_budget_mw` is the downstream budget after accounting for shared host power. A port's `reserved_mw` covers its commitments, including outstanding offers, funded starts and estimated losses. `power_policy` is the configured policy. `type_c_ma` is what a target can draw at 5 V from the external supply before a PD contract, or 0. The port asks the cable's marker for its identity before the first offer, and the device for its sink capabilities and identity once a contract settles. `cable`, `pd_sink_pdos` and `pd_identity` hold the answers until the device detaches. `None` or zeros mean it hasn't answered.

Connector and input voltages are estimates from the board's dividers. Each of the `thermistors` says what it sits beside. Temperatures are in millidegrees Celsius. Missing samples are `None`.

A board with current monitors reports `power_monitors` for its inputs and, for each port, `current_ua` and the monitor's own `monitor_mv`. Currents are in microamps, positive toward the target. Rev A reports none.

`host_power_short` stays set while ports wait for host power or retry after an overload. A waiting port reports `WaitingPower` without a port error. The `power` pin in `faults` can pulse without a fault.

On a trip, `fault_sample` keeps the first fault's uptime, connector voltage, protection inputs and active and pending contracts. Cleanup failures leave that sample intact. The port clears it on successful attachment, re-enabling or release from a fault hold.

## Read the Timeline

The hub records every port's VBUS and power agreement about 100 times a second and keeps the last 25 samples, about 250 ms. Request 11 returns them oldest first and leaves them in place. Ask often enough for replies to overlap, then skip samples you already have. Use the recorded times. The interval varies with the ADC loop, and a busy hub can miss a sample.

`ms` is the hub's uptime for all 5 ports in the sample. Start again when `boot` changes. It's the same ID the log uses. `mv` holds single ADC conversions, with `None` for a failed one. `power` is what each port agreed to supply and how, or `None` without an agreement. `current` holds a scan of the port current monitors that finished since the previous sample, with the uptime it started at.

## Read the Log

Request 9 reads the hub's 64 KiB RAM log. Reads leave the log intact, so multiple clients can follow it independently. Request at least 228 bytes for the header and the longest entry. Shorter requests stall. Firmware without log support stalls request 9.

Set `wValue` to the low 16 bits of the byte position since boot. The reply starts with a fixed little-endian header.

| Bytes | Field       | What It Gives                                                                         |
| ----- | ----------- | ------------------------------------------------------------------------------------- |
| 0–3   | `boot`      | A random ID for this start. Compare positions and uptimes only within a boot.         |
| 4–11  | `oldest`    | Position of the oldest entry the hub has                                              |
| 12–19 | `start`     | Position of the first entry in this reply                                             |
| 20–27 | `uptime_us` | Hub uptime when it prepared the reply, in microseconds. Use it to set entries' times. |

1. Start at position 0. On the first reply or a change of `boot`, use `oldest` as the next position.
2. Within the same boot, resume at the end of the last entry read. If that position is below `oldest`, record the gap and resume at `oldest`.
3. Check the full `start` before consuming entries. Positions 64 KiB apart have the same `wValue`. If `start` differs from the expected position, request that position again.
4. Advance by the number of entry bytes consumed. An empty payload after the header means you've caught up.

Each entry is a newline-terminated ASCII line containing uptime in microseconds, a level (`E` for error, `W` for warning or `I` for info) and a message. Display the message as written. Its wording can change between releases.

## Send a Command

Use the port's next command ID, incrementing `command_id` and wrapping from `0xffffffff` to 1. USB accepts one command per port at a time. Read `Status` until the ID matches and `command_result` leaves `Pending`. The port retains that result and its `command_generation` until it accepts another command. Other ports can accept commands during the exchange.

Send `PolicyChange` with request 10 OUT. It gives a policy for each port it changes and `None` for the rest, and needs at least 1 change. The hub applies them all or none. Policies belong to the connector, so they need no attachment generation. A restart replaces them with the [boot preset](#store-presets), or with Automatic.

A rejected policy stalls the transfer. Read request 10 IN for `Option<(PolicyChange, CommandError)>`. The read consumes the reason and the next write clears it. Serialize the exchange and use the reason only when the returned change matches.

`Supply` drives a fixed voltage with a current limit, without CC or PD. Every selected port must be switchable. A disabled port keeps the setting until the hub restarts. The enabled ports must fit the available input profile and budget together, including their previous commitments during a transition. Refusal leaves all settings unchanged. Read `Supplying`, `contract_mv` and `contract_ma` for the active setting. `vbus_ok` reports whether measured voltage is within 5%. Loss of sufficient input disables the output and retains the policy.

Enable and Disable act on the connector. Send `Enable(Some(setpoint))` for a manual supply or `Enable(None)` for USB. A mismatch returns `StalePolicy`. Read the policy again before retrying.

`PowerCycle` requires the same live attachment or an active manual supply. A supply cycles at its applied setting without CC negotiation. DFU, Restart and Debug USB require the same attachment generation and a settled PD contract. The target must list the action on that connector. DFU also requires the DFU USB action (`0x0606`) so the host can reach the target after it restarts. A pending action list gives `NotReady`. A missing action gives `Unsupported`.

| Result                      | What the Host Knows                                                                               |
| --------------------------- | ------------------------------------------------------------------------------------------------- |
| Enable complete             | The port is enabled. Check its output or wait for a contract before sending an Apple command.     |
| Disable complete            | Source requests are off. A port that was already faulted may still have voltage on its connector. |
| DFU or restart acknowledged | The target acknowledged the PD message. Check USB enumeration for its resulting mode.             |
| DFU or restart unconfirmed  | The target may have acted despite the missing GoodCRC.                                            |
| Debug USB complete          | The target confirmed the requested pin mapping.                                                   |
| Debug USB acknowledged      | The target acknowledged delivery. Its mapping could not be confirmed for this command.            |
| Debug USB failed (mapping)  | The target reported a different pin mapping.                                                      |

`debug_usb_mapped` records the latest primary-pin mapping reported on this attachment. A late pin report updates this observation. The command keeps the outcome established at its deadline.

`EnterBootloader` acknowledges before the reset. Wait for the matching boot ROM on the hub's management port. `Setting` acknowledges after saving to flash. `Name` sets the hub name and `PortLabel` labels a port. An empty label clears either. Other labels allow up to 16 printable ASCII characters with no surrounding spaces. Brightness ranges from 10 to 100 percent, with a default of 50. The hub refuses a change it can't save.

## Store Presets

`Status.presets` holds 4 slots and the boot slot. A preset is a name and a policy for each port. Send `PresetChange` with request 12 OUT. `Save` stores a preset in a slot, which is also how to rename one, `Remove` clears a slot and `Boot` chooses the slot whose policies the ports start with, or none. The transfer acknowledges after saving to flash, as `Setting` does.

A refused change stalls: a slot past the 4th, an empty name, a name another slot has, a policy the hub can't apply, or an empty slot to remove or start with. Removing the boot slot clears that choice. To apply a preset, send its policies as a `PolicyChange`.

The hub applies the boot preset whenever it starts, before any host connects. A supply waits for an input that can power it.

## Report Targets

One host holds the session. Send a full `HostReport` with a new nonzero session ID to acquire a free hub. Renew with the same ID within 3 seconds. Another host's report is refused while the lease is active. After expiry use a new ID. USB reset, suspend and `End` release the session.

Each report replaces the previous report. A port entry applies only to the matching attachment generation. The hub keeps the host's USB observation until that entry is omitted, the attachment changes or the session ends. A KIS observation identifies Apple Debug USB. `KisDfu` means the host confirmed DFU over that interface.

The port retains its last known target ECID across USB mode changes and host disconnects. A different target ECID replaces it. An ambiguous or non-Apple device clears it, as does finding that ECID on another connector. In Port DFU the observed ECID belongs to the port controller.

After DFU or restart, `request` records what the hub sent and when. Confirmed DFU clears it. A restart clears after 15 seconds. After 15 seconds a DFU request clears when the host sees another mode or the settled attachment changes. A sustained unplug, port fault, disable or running restore also clears the request.

Report `operation` with the target ECID, job kind and phase. Report installation progress below 100, and include `fetch` only while a `Preparing` job waits for its image. Report 100 and `Complete` when the whole job succeeds, including requested setup.

For a successful Mac restore with a confirmed erase and shutdown requested, report 100 and `ShuttingDown` on the attachment that finished. When that Mac opens CC, the hub keeps the port off until unplug or an explicit power command.

Only two phases require power protection. `Preparing` keeps the host feed while the agent gets the image and enters DFU or recovery. `Running` also protects the contract and blocks DFU and restart. Preflight, Trust, unlock, restart, setup and results impose no power reservation. The button skips active jobs.

Keep reporting across expected restarts, using `Usb::Absent` while the target is off USB. Keep the result on the same attachment until a new job replaces it or the device leaves. A matching entry with an empty `operation` clears the hub's copy. If the entry is missing or the session ends, the hub keeps the last phase and its power requirements. An absent `observed` means progress is stale.

## Confirm a Button Restore

A host with `restore_ready` set can receive a restore request from the button. Set each port's `restore_access` to the route the host can use. A target can enter DFU through the connector, enter recovery from a running system, or already be in a supported DFU or recovery mode. The hub checks the observed mode and ECID for routes that rely on host identification.

1. A `Gesture::Restore` button event asks the host to identify the selected devices. Use its port mask and attachment generations to locate them. Request DFU or recovery only where needed for identification.
2. Reply with `HostControl::Identified(RestoreSelection)`. Include the session ID, the button event ID in `request`, and each identified ECID once in `ecids`. Fill unused slots with zero. An empty selection closes the prompt. Image downloads and installation preparation can wait until confirmation.
3. The hub shows the number of identified devices. A three-second hold publishes that selection in `Status.confirmed_restore`. A tap dismisses it. The selection stays the same if devices move, disappear or return.
4. Process each confirmed session and request ID once. Locate its ECIDs anywhere on the hub at submission and start each available device independently. A device absent at submission is skipped. Ending the host session closes its prompt.

The host sets `Reported` when the restore worker reports success and exits with code 0. Verify the next boot separately if you need to confirm it.
