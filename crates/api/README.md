# Agent socket

`iasisd` serves its clients on a local Unix socket, which Windows has too: the `iasis` command line, the Mac app and any other client. This crate defines the messages, and [`fixtures/`](fixtures) holds an example of each, with every field set and every value of every enumeration. A client's models read each fixture and write it back unchanged; the Mac app tests this. `diagnostics.json` holds the `diagnostics` reply, which only the command line reads. After a change to the messages, `IASIS_FIXTURES=write cargo test -p iasis-api` rewrites the fixtures.

| Agent                            | Socket                                                     | Whom the agent serves                                                      |
| -------------------------------- | ---------------------------------------------------------- | -------------------------------------------------------------------------- |
| macOS, for the login session     | `~/Library/Application Support/com.hydaz.Iasis/agent.sock` | The agent's user                                                           |
| Linux, as the `iasisd` service   | `/run/iasis/agent.sock`                                    | Root, the `iasis` group, and the person signed in at the computer (polkit) |
| Windows, as the `iasisd` service | `%ProgramData%\Iasis\cache\agent.sock`                     | Administrators and the person signed in at the computer                    |
| With `IASIS_HOME` set            | `$IASIS_HOME/agent.sock`                                   | As above                                                                   |

On Linux any local user can connect; the agent reads the client's credentials and answers anyone else with an error, then closes the connection. On Windows the socket's access list refuses anyone else at connect.

**A client can erase every attached target.** Grant access accordingly.

## Requests

A client writes requests and reads replies as JSON, one to a line. A request is an object with an `op`:

| `op`                 | Other fields              | Effect                                                               |
| -------------------- | ------------------------- | -------------------------------------------------------------------- |
| `state`              |                           | Reply with the state once                                            |
| `watch`              |                           | Reply with the state now and again each time it changes              |
| `plan`               | `hubs`                    | Reply with what a restore would install on each target               |
| `restore`            | `hubs`, `latest`, `after` | Erase and restore the confirmed attachments on those hubs            |
| `revive`             | `hubs`, `latest`          | Repair the confirmed attachments on those hubs and keep their data   |
| `dfu`                | `hubs`                    | Signal the selected attachments into DFU                             |
| `reboot`             | `hubs`                    | Signal the selected attachments to restart                           |
| `advance_setup`      | `hubs`, `setup`           | Advance Setup Assistant independently on each selected device        |
| `power`              | `hub`, `port`, `on`       | Enable or disable a port                                             |
| `debug_usb`          | `hub`, `port`, `on`       | Carry the target's Apple Debug USB on its USB 2 pair, or take it off |
| `brightness`         | `hub`, `percent`          | Save one hub's light level                                           |
| `rename`             | `hub`, `name`             | Save one hub's display name                                          |
| `update`             | `hub`, `bytes` or null    | Write IasisOS: the image the agent carries, or the UF2 sent          |
| `sharing`            | `enabled`                 | Configure USB Internet Sharing on the host                           |
| `import_supervision` | `pkcs12`, `password`      | Replace the supervision identity with the one in a PKCS #12 archive  |
| `export_supervision` | `password`                | Reply with the supervision identity in a PKCS #12 archive            |
| `download`           | `model`, `build` or null  | Fetch a model's newest signed release, or the one of `build`         |
| `releases`           | `model`                   | Reply with the releases Apple signs for a model, newest first        |
| `import`             | `name`, `bytes`           | Check the IPSW archive sent and keep it in the store as `name`       |
| `remove`             | `image`                   | Delete an image by its `id`, or cancel its download                  |
| `catalog`            |                           | Reply with every model the store can fetch images for                |
| `diagnostics`        | `hub`                     | Reply with what the agent reads from the hub and finds on its USB    |

`hub` is the serial as sixteen hexadecimal digits, and ports are numbered 1 to 5.

A request with `bytes` is followed on the connection by exactly that many bytes of the file it sends, and the next request comes after them. The agent reads them as they arrive and keeps only what it checks: an imported archive enters the store whole, under its name, once every member's checksum matches. A refused upload is answered with the reason, and the agent then closes the connection.

A reply is `"ok"`, `{"error": "…"}`, `{"state": {…}}`, to `catalog` `{"catalog": […]}` with each model's `identifier` and `name`, to `releases` `{"releases": […]}` with each release's `os`, `version`, `build` and `bytes`, to `plan` `{"plan": […]}`, to `export_supervision` `{"supervision": "…"}` with the archive in base64, or to `diagnostics` `{"diagnostics": {…}}`. After `watch` the connection carries only states.

**A `restore` request erases its targets with no further confirmation.** A client asks its user first. Each entry in `hubs` names a `hub`, its `session` and its `targets`, copied from the state the user reviewed. Each target has its `port`, `generation` and the port's `ecid` when it has one; an unidentified target is selected by its attachment. The agent checks every hub before it asks any: a changed session, attachment or ECID refuses the whole request, as does a target it would not restore now, named by its port and device with the reason, and the client confirms again. `dfu` and `reboot` select and refuse their targets the same way.

A restore takes, for each target, the newest image in the store that Apple still signs. With `latest` true it takes the newest release Apple signs, fetched first if the store lacks it. `plan` says beforehand what there is to choose from: each entry has the `hub`, the `port` and an `offer`, which is null while the agent does not know the target's model. An offer has the `latest` release Apple signs and the newest `held` image that fits, each a release or null, and a `problem` when the catalog could not be asked. A client asks its user only when `held` is older than `latest`.

`advance_setup` requires a `setup` object with `language` and `locale`, for example `{"language":"en-AU","locale":"en_AU","enroll":true}`. Enrollment defaults to false. An erase can include this object at `after.setup` for iPhones and iPads, and set `after.shutdown_macs` to power off Macs. Omitting `after` requests a plain erase and restart.

`advance_setup` accepts the selected attachments and returns one submitted run per target, in request order. The agent validates each target at execution. A stale or busy target can fail while the others proceed. Language and region already accepted by Setup Assistant are preserved and the step records the actual values. On a device still in Setup Assistant, the agent confirms activation even when enrollment is off. A device that reports setup is already complete skips the requested setup steps. When enrollment is requested, the device uses its assigned configuration. A device that requires sign-in or is waiting for management to release it reports `on_device`. Acknowledgement completes the enrollment request.

To follow a restore, revive or setup operation, `watch` on the connection that sent it. The state's `submitted` holds one result per target in request order, each null until the agent has an outcome, including when the hub has left USB. The stream closes after delivering every result. The `submitted` result is the completed run, including every requested step. An enrollment refusal leaves the restore and any completed region step intact.

```sh
printf '{"op":"state"}\n' | nc -U /run/iasis/agent.sock
```

`diagnostics` reads the hub and the host's USB when it is asked, for a person looking into a problem. Its `status` is the hub's own status as IasisOS reports it, in the hub protocol's terms, which change with IasisOS: voltages, raw thermistor counts, faults, PD counters and what the hub keeps of each port. `hub` is where the hub's USB 2 hub sits, as a `bus` and `port_chain`, and `upstream_mbps` the rate to the host. Each of its `ports` has its `number`, its `usb2` path, its `superspeed` companion (`state` `mapped` with its `topology`, `unavailable` or `ambiguous`), the `devices` the host enumerates there, and the agent's `assessment` of the port as a sentence. Each device has its `topology`, `vendor_id`, `product_id`, `serial_number`, `product`, `speed` (`unknown`, `low`, `full`, `high`, `super`, `super_plus`) and, for an Apple device, `apple`: its `mode`, `model` and `ecid`.

## State

| Field         | Meaning                                                       |
| ------------- | ------------------------------------------------------------- |
| `version`     | The agent's release version                                   |
| `hubs`        | Every attached hub                                            |
| `submitted`   | On a connection that submitted work, its results; else absent |
| `images`      | The image store                                               |
| `preferences` | Saved choices for setup and erasing                           |
| `sharing`     | USB Internet Sharing                                          |
| `supervision` | The supervision identity                                      |
| `missing`     | Software the host lacks that some of Iasis needs              |

Each hub has its `serial`, `name` (empty for an unnamed hub), `session` ID, the IasisOS `firmware` version it runs, `upstream_mbps` (the negotiated rate between the host and the hub, or null), `supply`, `pool`, `host` and `restores` (a host holds the hub, and it takes restore requests), `brightness`, its `ports` and a `notice`: why the hub cannot be read, or why its last restore request came to nothing. A hub that cannot be read has no ports.

`update` is the IasisOS the agent carries when the hub runs another: its `version`, and whether it is `required`. A hub on a build the agent cannot talk to has no ports and no notice until it takes it; an `update` request with no file writes it.

`supply` is what powers the targets: `brick` for a USB-C power supply, `host` for the host's USB port alone, or `off`. With a power supply, `pool` has its `budget_mw` for the targets and the `allocated_mw` committed to the powered ports; otherwise it is null.

When present, `restore_power_warning` reports an active shared limiter on a host-powered target supply. Desktop clients show the warning before requesting an image plan or starting work.

Each port has:

| Field                      | Meaning                                                                                                                      |
| -------------------------- | ---------------------------------------------------------------------------------------------------------------------------- |
| `number`                   | 1 to 5                                                                                                                       |
| `generation`, `occupied`   | The attachment generation, and whether the port is occupied                                                                  |
| `device`                   | The known model, product or Apple family name, `Apple Device` for an unidentified Apple target, or null                      |
| `model`, `serial`          | The model identifier, such as `Mac17,3`, and the hardware serial number, or null                                             |
| `ecid`                     | The target's ECID as sixteen hexadecimal digits, or null                                                                     |
| `usb`                      | What the host finds on the port's USB: `absent`, `other`, `ambiguous` (several devices) or `apple`; null until it has looked |
| `mode`                     | With `usb` `apple`, its mode: `dfu`, `port_dfu`, `kis_dfu`, `kis`, `recovery`, `restore` or `booted`                         |
| `light`                    | What the port's light shows: `hue`, `pulse` and `dim`                                                                        |
| `hint`                     | What the port waits for or the device needs, or null                                                                         |
| `link`                     | USB link: `usb2`, `usb3`, `usb` for unknown speed, or null                                                                   |
| `power`                    | `source` (`pd` contract or `usb` allowance), `millivolts` and `milliamps` for an externally supplied port, otherwise null    |
| `allocated_mw`             | Power supply capacity committed to the port, including voltage tolerance and the USB starting allowance                      |
| `fault`                    | Why the port faulted, in the words the hub's display uses, or null                                                           |
| `dfu`, `reboot`, `restore` | The actions the target would take now. A target that can be restored can be revived                                          |
| `advance_setup`            | An identified, idle, booted iPhone or iPad whose Setup Assistant is not known to have finished                               |
| `enabled`                  | Port power is enabled                                                                                                        |
| `job`                      | `operation` (`restore` or `revive`) and its `phase` (`Preparing`, `Running`, `Reported`, `Unconfirmed`, `Failed`), or null   |
| `awaiting`                 | The `id` of the image the port's restore waits for, otherwise null; the images' `fetch` says how much is here                |
| `run`                      | The ordered steps requested on this target, or null                                                                          |
| `needs`                    | The `id` of the entry in `missing` the target's restore waits for, or null                                                   |

The hub keeps a target's `ecid` for as long as its attachment lasts, so a Mac that has started up and left USB is still the device on its port. A device that restarts can come back as a new attachment: after a restore or revive, and after a DFU or restart the agent sent, the port keeps the device's identity until it returns, another device shows itself, or 60 seconds pass. A device moved to another connector is identified again there. The agent notes the model and serial number of each ECID it identifies, so a mode that gives the ECID alone still names the device.

`hint` is the most pressing of `restarting`, `entering_dfu`, `dfu_not_confirmed` (DFU was sent and no host saw the device in DFU), `waiting_for_image`, `continue_on_device` (a step needs someone at the device), `waiting_for_power`, `unlock` (an Apple device answers the hub but stays off USB until it is unlocked), `not_dfu_port` (the Mac reports that this connector lacks DFU USB) and `identifying` (a new attachment whose device is not yet known). A faulted port has none. While an operation runs, its steps report it, and the hint only says what the port waits for.

The hub reports its current USB job in `job`. The agent owns `run` from submission through completion. Each step has a `kind` (restore, revive, set_region, activate or request_enrollment) and a `state` (pending, active, complete, failed, unconfirmed, on_device or skipped). Restore and revive carry the selected `system` (OS, version and build) once the image is known, and retain the nested restore `progress` (current activity and estimated overall percent). A region step carries its language and locale. A failed or unconfirmed step carries its own `error`. An `on_device` step uses that field to explain where to continue. Later steps that cannot run are skipped.

An active restore or revive step can carry `estimated_completion_at`, an RFC 3339 UTC timestamp with whole-second precision. The agent estimates completion from the expected duration, observed transfer rate and device milestones. Clients show a countdown while the timestamp is in the future. A countdown covering several restores uses the latest timestamp when every active restore or revive in scope has a current estimate. The step state reports the outcome.

A port keeps its run while the run is under way, until its device is back from the restart that ends a restore or revive, and after a step that failed, is unconfirmed or continues on the device, for as long as the same device stays. Targets without an ECID are identified by hub session and attachment generation until their identity is known.

`light.hue` is `off`, `red`, `green`, `white`, `blue`, `amber` or `purple`, with the meanings in the [light table](../firmware/README.md#controls-and-status). A client that draws the port in that colour agrees with the hub.

`images` has the `images`, one for each IPSW archive the store holds or is still to fetch, and the `fetch` under way: the `id` of its image, its `version` and `build`, and its `done` and total `bytes`. Each image has:

| Field                    | Meaning                                                |
| ------------------------ | ------------------------------------------------------ |
| `id`                     | The store's name for the archive, which `remove` takes |
| `os`, `version`, `build` | The system and release                                 |
| `bytes`                  | Size of the archive                                    |
| `models`                 | Names of the models it restores                        |
| `ready`                  | The archive is in the store                            |
| `error`                  | Why it could not be fetched, or null                   |
| `path`                   | The archive's file once it is in the store, or null    |
| `fetched`                | It came from Apple's catalog rather than from a file   |
| `in_use`                 | A restore is reading it; `remove` takes it out after   |

Archives for different models share version and build numbers, so only the `id` names one.

`sharing.enabled` is the saved USB Internet Sharing setting. Each entry in `sharing.ports` names a `hub` and `port`; `active` means the port's gateway is running. A `problem` on the sharing state or on a port describes a failure.

Each entry in `missing` has an `id`, the `name` of what to install or fix, a `url` to get it from (null when the `reason` says what to do) and a `reason`, a sentence saying what can't be done without it. The agent looks again every few seconds, so installing or fixing it takes effect without a restart. On Windows, Apple Devices or iTunes brings Apple's service, without which the host can't take a running iPhone or iPad into recovery to restore or revive it. On Linux, a system usbmuxd that takes connections and stops answering is one, with no `url`: restores reach restore mode and running devices through it.

`supervision` is the identity the host pairs with as the supervisor of iPhones and iPads that list its certificate: the certificate's common `name` and the `certificate` in base64 DER, for an enrollment profile's supervising host certificates. A `problem` says why the host has no usable identity. `import_supervision` and `export_supervision` carry the identity, private key included, in a PKCS #12 archive in base64, encrypted with `password`.
