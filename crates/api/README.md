# Agent API

Clients connect to `iasisd` over a Unix socket. Socket access grants control of the attached hubs, including device erasure.

| Host    | Socket                                                 | Client Access                                                |
| ------- | ------------------------------------------------------ | ------------------------------------------------------------ |
| macOS   | `~/Library/Application Support/tools.iasis/agent.sock` | The agent's user                                             |
| Linux   | `/run/iasis/agent.sock`                                | Root, members of the `iasis` group and the active local user |
| Windows | `%ProgramData%\Iasis\cache\agent.sock`                 | Administrators and the active local user                     |

Setting `IASIS_HOME` moves the socket to `$IASIS_HOME/agent.sock`. On Linux the agent checks credentials after accepting a connection. Windows checks permissions when a client connects.

On Linux and Windows, exporting the private key or replacing the supervision identity requires elevation. Linux uses the polkit action `tools.iasis.supervision`. On Windows, send those requests to `administrators.sock` beside `agent.sock` from an elevated client.

## Send a Request

Write one JSON object per line. For a snapshot on Linux:

```sh
printf '{"op":"state"}\n' | nc -U /run/iasis/agent.sock
```

Each reply occupies a single line and contains `"ok"`, `"firmware_current"`, an object with an `error` string, or a named result such as `{"state":{…}}`. A `watch` request streams the initial state and each change on the same connection. Open another connection to issue further commands.

| Requests                                                                           | Use                                                                           |
| ---------------------------------------------------------------------------------- | ----------------------------------------------------------------------------- |
| `state`, `watch`, `diagnostics`                                                    | Read agent state or query one hub's live USB and firmware diagnostics         |
| `timeline`                                                                         | Stream [voltage and events](#timeline) for 1 port                             |
| `report`                                                                           | Read recent events as a [report](../iasis/README.md#save-a-diagnostic-report) |
| `plan`, `restore`, `revive`, `advance_setup`, `cancel_job`                         | Identify devices, submit work or withdraw a job waiting for an image          |
| `dfu`, `restart`, `power_cycle`, `power`, `set_power_policy`, `debug_usb`          | Control a device or port                                                      |
| `rename`, `brightness`, `update`                                                   | Change hub settings or write firmware                                         |
| `save_preset`, `rename_preset`, `apply_preset`, `remove_preset`, `set_boot_preset` | Store, apply or remove a hub's [presets](#presets)                            |
| `set_confirmation`                                                                 | Stop or resume asking before a [hazard](#presets)                             |
| `catalog`, `releases`, `download`, `import`, `remove`                              | Find, fetch, import or remove an IPSW                                         |
| `cancel_download`, `retry_download`                                                | Cancel a transfer, dismiss its error or retry it                              |
| `sharing`, `restore_settings`                                                      | Turn USB internet sharing on or off, or change the restore settings           |
| `create_supervision`                                                               | Generate a supervision identity when the agent has none                       |
| `check_supervision_access`                                                         | Check import or export access before asking for the archive password          |
| `import_supervision`, `export_supervision`                                         | Replace or export the supervision identity                                    |

Wait for `"ok"` from `check_supervision_access` before prompting. Linux may ask for administrator approval at this point. The agent checks access again on each import or export. Both operations require a nonempty backup password.

Use the [request examples](fixtures/requests.json) and [reply examples](fixtures/replies.json) for field names and encodings. For `import` or `update` with a byte count, write exactly that many raw file bytes immediately after the newline. Read the reply before sending another request. The agent closes the connection if an upload is refused with bytes outstanding.

## Submit Work

1. Send `plan` on a dedicated connection with `operation` set to `restore` or `revive` and the selected hubs, sessions, ports, generations and known ECIDs. Supply any restore overrides as `options`. The agent validates these against saved settings before pairing or entering recovery. Display each `preparing` instruction in place of the previous one. An empty string clears it. Closing the connection cancels preparation. A preparation error ends the whole request without starting jobs.
2. For Restore, a non-null `plan.software` gives the message and button labels for a choice between local and latest software. Resolve that choice before confirming erasure. Send back `plan.options` unchanged and each planned ECID with the selected build, if known. Prefer `offer.held` by default or `offer.latest` for the latest release, falling back to the other if absent. Send `latest` for devices with no known build. For Revive, send the selections in `prepared` directly to `revive`. These contain current attachment generations after any mode changes.
3. `restore` returns a `submission`. Each confirmed ECID maps to a job ID in `jobs` or a reason in `skipped`. Display skipped devices even when other jobs started. `revive` and `advance_setup` return a list of job IDs. Read `state.jobs` or send `watch` on any connection to follow them. Each job names its device and `device_kind` for an icon. The agent retains active jobs and up to 64 finished jobs, including results for devices that have left. An empty list of IDs means no work started.

A job appears only after its initial record is saved. If `can_cancel` is true, send `{"op":"cancel_job","id":12}` for job 12. Acceptance prevents the worker from starting. Cancellation can be refused if the image has become available. Cancelling a job leaves other jobs and explicit downloads alone.

Job IDs and saved results survive agent restarts. Reconnect and watch the same IDs. A live result can be newer than the saved record if storage fails. The agent reports the failure in the operation. After a restart, an interrupted step is `unconfirmed` and later steps are skipped. A recorded installation or erase result survives that interruption. The agent never resumes an interrupted install automatically.

Revive, DFU, restart and standalone setup use physical port selections. A known ECID must still match. A firmware update excludes device work on the same hub and known downstream Iasis hubs. Updating stops power on every port and resets the policies to enabled Automatic. A bundled update returns `"firmware_current"` without restarting if the hub already runs that image or a newer compatible release. An explicit upload bypasses version and protocol checks. The agent rejects an image that excludes the hub's hardware ID.

Use a model identifier from `catalog` to request its signed `releases`. Match each release's `image` to `state.images.images[].id` by SHA-256. Several models can use the same file, and a build number alone can identify several files.

Both `catalog` and a stored image's `models` include the name and identifier. Use `ambiguous` to show identifiers alongside names that more than one model shares.

For a pending image (`ready: false`), `error` means the transfer failed. Otherwise, the entry matching `images.fetch.id` is downloading and the others are queued. Pass the image ID to `cancel_download` or `retry_download`. A restore protects its download while `in_use` is true. For a stored file, `remove` refuses while a restore is using it.

If `state.images.error` is set, show it in Images and disable image management, restore and revive. Hub status, diagnostics and port controls remain available. Restart the agent after resolving the error to reopen the store.

## Settings

`state.restore_settings` contains the host's defaults for shutdown and setup after an erase. Send `restore_settings` with only the fields you want to change. For a single operation, send overrides in `restore.options` or `advance_setup.setup`. A restore that skips setup rejects setup overrides.

`state.sharing.enabled` is the saved preference. Use `ready` for the host's sharing indicator and `ports[].active` to see which ports are sharing. `state.sharing` is null on Windows.

## Read a Port

Hubs are identified by a 16-digit hexadecimal USB serial. Show a hub by its `title`, which tells apart connected hubs that share a name. Ports are numbered 1–5. Use the action flags on each port to enable controls. Offer Restore and Revive when every selected device allows `restore`. `needs` identifies the entry in the agent's `missing` list that alone prevents the restore, with instructions for fixing it. `state.overall` summarises every hub for a menu bar or tray icon.

The port's `status` describes current activity. For `working` and `finished`, use `kind` to select the operation in `operations` for the row indicator. An unsuccessful or unconfirmed erase takes precedence over setup. A `working` status also carries progress. Display any retained `fault` even when the port is off.

| Field                             | Contract                                                                                                                                                                                                                         |
| --------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `generation`, `ecid`              | The generation identifies the attachment. The ECID identifies an Apple device across mode changes.                                                                                                                               |
| `device`, `kind`                  | The display name and an optional icon hint. An unidentified Mac is named `Mac`. A downstream Iasis hub uses its `title` and kind `iasis`. A port set to supply has kind `power_supply`. Catalog entries use the same icon hints. |
| `downstream_hub`                  | The serial of a directly connected Iasis. Match it to `state.hubs` for the child hub's title, session and status.                                                                                                                |
| `usb_device`, `connected_devices` | The port's USB device, and any behind a third-party hub. `vendor` names the holder of the USB vendor ID, which can differ from the brand.                                                                                        |
| `pd_partner`                      | What a USB PD device calls itself. Its charging controller can have a different vendor from its USB device.                                                                                                                      |
| `orientation`, `cable`            | The CC pin and marker's `active`, `milliamps` and `usb` ratings. `supported` is false for active cables, continuous VCONN or reserved terminations. 0 mA means no power path.                                                    |
| `serial`                          | The USB serial of a peripheral, the serial of a downstream hub or the hardware serial of an Apple device, when known.                                                                                                            |
| `usb`, `mode`, `link`             | What the host sees, the Apple device's mode and the link speed. A powered device can be absent from USB.                                                                                                                         |
| `debug_usb`                       | The host sees Apple Debug USB on the port. It's connection information, not a mode, and can sit beside a direct link, so it doesn't say how `link` is carried.                                                                   |
| `dfu`                             | Send `enter` targets and skip `complete`. Null blocks the selection. A reported DFU mode alone says nothing about a busy or ambiguous attachment.                                                                                |
| `advance_setup`                   | With the host defaults, include `check` (pair and assess) and `advance` (work confirmed). Skip `complete`. Null disables the action for the whole selection.                                                                     |
| `job`, `operations`               | Latest job ID and operation results for this attachment. A result survives an expected restart and clears when the device leaves or another job starts.                                                                          |
| `hint`                            | Connection or capability limitation. Show its `title` alongside the device and `detail` in the inspector.                                                                                                                        |
| `awaiting`                        | ID of an IPSW being fetched for this port. Match it to `images.fetch` for download progress. Use the image ID for removal too. Several archives can share a build number.                                                        |
| `light`, `fault`                  | The physical light's colour, pulse and dimming, and any fault shown on the hub. See the [hub controls](../../hardware/boards/iasis/README.md#controls).                                                                          |

In a `diagnostics` reply, a port's `dfu_refusal` says why `dfu` would be refused, from the same check the agent makes. It's absent when DFU would be signalled. Read the USB descriptors in `devices` independently of it.

A job can include more than one operation. For example, Restore and Advance Setup report their results independently. The restore step records installation and the media-key erase verdict separately. An explicit erase failure skips automatic setup. An unconfirmed erase stays unconfirmed even when setup succeeds.

On iPhone and iPad, `installed_at` records successful installation while the restore step stays `active` through first boot. Show `restarting` without a percentage or estimate. If startup can't be confirmed, the step ends `unconfirmed` with `installed_at` intact and automatic setup is skipped.

Use the ordered `operations` on jobs and ports for presentation. Each operation has a `kind`, a `state`, a short `status` and optional `detail`. On a working port, an `intervention` waits for input and resumes automatically. On a finished port the operation has stopped. Setup that was already complete counts as successful. Setup skipped because installation failed is absent. The job's `run` keeps the individual steps, prompts and diagnostic details for history.

An enrollment acknowledgement means the device accepted the request. `advance_setup` can offer enrollment before the agent knows whether a configuration is assigned. A refusal includes the error description, domain and code supplied by the device.

A restore estimate is an optional UTC timestamp, also in a `working` status as `finish_at`. For a batch, show the latest estimate only while every active restore or revive has a future estimate.

## Show a Port

Each port and hub also carries a `display`: the words the Iasis apps show, in the agent's order and precedence. Render it as it stands and choose your own icons, colours and layout. Scripts should read the fields above, which keep their meaning when the wording changes.

| Field                      | Contract                                                                                                      |
| -------------------------- | ------------------------------------------------------------------------------------------------------------- |
| `name`                     | What's attached. `placeholder` marks a stand-in such as `Unknown Device`. Null for an empty or disabled port. |
| `status`, `power_status`   | What follows the name in a list of devices or of power outputs. `alert` means something failed.               |
| `policy`, `rating`         | The limit or priority, and what the port supplies: its measured power, else the setpoint or agreement.        |
| `power`, `link`, `sharing` | An icon's `kind` and its `help` text.                                                                         |
| `activity`                 | `kind`, optional `percent` and `help`. If `standalone` is true, show it alongside the listed operations.      |
| `note`                     | The fault, or how to resolve a limitation of the connection.                                                  |
| `details`                  | Labelled facts by group: `identity`, `connection`, `cable`, `connected` and `power`. Skip an empty group.     |

A fact has a `label`, a `value` and an `alert` flag. Optional `help` supplies a tooltip and `info` supplies an explanation behind an info button. While a fact with `live` set to `voltage` is on screen, show the [timeline](#timeline)'s `average_mv` in place of its value.

A hub's `display` gives the header's `message`, `link` and `budget`, its `power` and `about` facts, and each port's policy in `policies`. The budget counts measured use on a hub with power monitors and reservations on the others.

## Port Power

Use `power` with `hub`, `port` and `on` for a physical port, including an empty one. Check `switchable` first. To enable a manual supply, include the observed setpoint in `supply`, for example `{"millivolts":12000,"milliamps":1500}`. Omit it for USB operation. A different supply setting or mode at enable time fails the request. Refresh before retrying. When `power_cycle` is true, send `power_cycle` with the same `hubs` selections as `restart`. An active manual supply can cycle without a USB device. The command waits for valid VBUS. USB can enumerate later.

Send one `set_power_policy` per hub. Use `limit` or `priority` with integer `watts` from 5 to 80, `supply` with `millivolts` and `milliamps`, or `{"mode":"automatic"}` to clear the [policy](../iasis/README.md#port-power). Check `switchable` before applying a supply setting. You can turn the output off while the change is pending. Wait for confirmation before turning it on or applying another setting.

```json
{
  "op": "set_power_policy",
  "hub": "80000000A515000F",
  "ports": [1, 2, 3],
  "policy": { "mode": "limit", "watts": 5 }
}
```

The configured `power_policy` survives unplugging or disabling the port until the hub restarts. `feed` identifies the port's actual supply path. Read `power` for the active agreement, Type-C allowance or manual output. Powering on uses the current policy. If the hub cannot make room for the whole change, the request fails and leaves the previous setting in effect. A supply that loses its budget turns off and needs an explicit enable.

The `supplying` status reports `voltage` as `at_setpoint`, `below`, `above` or `unavailable`. The hub compares measured voltage with a +/-5% window. Rev A has no current measurement.

`pool.budget_mw` is the available external power budget. `pool.reserved_mw` sums the ports' `reserved_mw`, including outstanding offers and estimated losses. These figures do not measure consumption.

On hubs with `has_power_monitors`, a port's `measured_ua` is the connector current in microamps, positive toward the device, and `measured_mw` is its product with the connector voltage. Either is absent without a reading. `measured_output_mw` sums the ports and `measured_input_mw` is the power at the external input. A `watch` stream carries new readings about once a second.

### Presets

A hub's `presets` each give a `name`, the 5 `policies` in port order and a `display` of each policy as the apps word it. `active` marks the preset the ports match. `boot` marks the one the hub starts with whenever it has power, before any host connects. Without one, every port starts on Automatic.

`save_preset` stores the policies in effect under `name`, replacing a preset of that name. The hub's `display.policies` words them the same way. A hub holds 4, and `presets_full` marks one with no slot free. `rename_preset` gives the preset `name` the name `to`. `apply_preset` changes every port together and fails without changing any if the hub can't make room. `set_boot_preset` takes a `name`, or null for none.

`state.confirmations` gives a `message` and an `ask` flag for `power_supply` and `boot_preset`. While `ask` is set, show the message and wait for agreement before making a port a supply or applying a preset that has one. Do the same with the `boot_preset` message before choosing a boot preset that has a supply, or saving policies that include one over the boot preset. The agent carries out what it's sent without checking. When the user chooses not to be asked again, send `set_confirmation` with the `hazard` and `"ask": false`. The CLI and the apps share the answer.

### Timeline

Send `{"op":"timeline","hub":"0123456789ABCDEF","port":1}` on a dedicated connection. The first reply gives the current average with an empty `samples` array. Recording starts with the next sample. Subscribers on the same hub share USB reads. Closing the last connection stops those reads.

```json
{
  "timeline": {
    "average_mv": null,
    "samples": [
      { "ms": 1800000012345, "mv": 5078, "current": { "ms": 1800000012341, "ua": 760400 } },
      {
        "ms": 1800000012355,
        "mv": 14884,
        "events": [
          { "label": "15 V 3 A contract", "contract_mv": 15000, "observed": false, "fault": false }
        ]
      },
      { "ms": 1800000012356, "mv": null }
    ]
  }
}
```

`average_mv` covers the last 250 ms. Samples are about 10 ms apart, timed in Unix milliseconds. Break the trace where `mv` is null. The optional `events` array lists changes at that sample. USB agreements and active manual settings come from the trace. A status observation (`observed: true`) can arrive later or miss a brief change. Editing a disabled supply produces no output event. The stream ends with an error if the hub disconnects or restarts.

On hubs with current monitors, each new scan appears once in `current`. `current.ms` is the scan's own start time and `ua` is in microamps, positive toward the device. A null `ua` means the port had no reading.
