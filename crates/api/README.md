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

Each reply occupies a single line and contains `"ok"`, an object with an `error` string, or a named result such as `{"state":{…}}`. A `watch` request streams the initial state and each change on the same connection. Open another connection to issue further commands.

| Requests                                              | Use                                                                           |
| ----------------------------------------------------- | ----------------------------------------------------------------------------- |
| `state`, `watch`, `diagnostics`                       | Read agent state or query one hub's live USB and firmware diagnostics         |
| `report`                                              | Read recent events as a [report](../iasis/README.md#save-a-diagnostic-report) |
| `plan`, `restore`, `revive`, `advance_setup`          | Identify devices, submit work and follow its progress                         |
| `dfu`, `reboot`, `power`, `debug_usb`                 | Control a device or port                                                      |
| `rename`, `brightness`, `update`                      | Change hub settings or write firmware                                         |
| `catalog`, `releases`, `download`, `import`, `remove` | Find, fetch, import or remove an IPSW                                         |
| `sharing`, `restore_settings`                         | Turn USB internet sharing on or off, or change the restore settings           |
| `create_supervision`                                  | Generate a supervision identity when the agent has none                       |
| `import_supervision`, `export_supervision`            | Replace or export the supervision identity                                    |

Use the [request examples](fixtures/requests.json) and [reply examples](fixtures/replies.json) for field names and encodings. For `import` or `update` with a byte count, write exactly that many raw file bytes immediately after the newline. Read the reply before sending another request. The agent closes the connection if an upload is refused with bytes outstanding.

## Submit Work

1. When the user chooses Restore, send `plan` with each selected hub, session, port, attachment generation and known ECID. The agent can interrupt an unidentified device to enter DFU or recovery. The reply lists each device with its model name, when the catalog lists it, and its image offers.
2. Ask the user to confirm erasure. Send the planned ECIDs in `restore`. The agent locates each available device on its current port and starts it independently. An absent device is skipped. Each job keeps the restore settings in effect when the agent accepts it.
3. `restore`, `revive` and `advance_setup` reply with job IDs. Read `state.jobs` or send `watch` on any connection to follow them. The running agent retains active jobs and up to 64 completed jobs, including results for devices that have left. An empty list of IDs means no work started.

Revive, DFU, reboot and standalone setup use physical port selections. A firmware update and device work on the same hub are mutually exclusive.

## Settings

`state.restore_settings` contains the host's defaults for shutdown and setup after an erase. Send `restore_settings` with only the fields you want to change. For a single operation, send overrides in `restore.options` or `advance_setup.setup`. A restore that skips setup rejects setup overrides.

`state.sharing.enabled` is the saved preference. Use `ready` for the host's sharing indicator and `ports[].active` to see which ports are sharing. `state.sharing` is null on Windows.

## Read a Port

Hubs are identified by a 16-digit hexadecimal USB serial. Ports are numbered 1–5. Use the action flags on each port to enable controls. `restore` also covers revive. A port's `hint` describes what needs attention, and `needs` identifies an entry in the agent's `missing` list with instructions for fixing it.

| Field                 | Contract                                                                                                                                                                           |
| --------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `generation`, `ecid`  | The generation identifies the attachment. The ECID identifies an Apple device across mode changes.                                                                                 |
| `usb`, `mode`, `link` | What the host sees, the Apple USB mode and the link speed. A powered device can be absent from USB.                                                                                |
| `advance_setup`       | Setup steps left, including any the agent couldn't check. Enable Advance Setup if it lists a requested step. Empty means none are left. Null means setup is unavailable.           |
| `job`, `run`          | The hub reports the restore job. The agent records each step and its outcome in `run`. It keeps a successful run for 5 seconds or until the restart wait ends, whichever is later. |
| `awaiting`            | ID of an IPSW being fetched for this port. Match it to `images.fetch` for download progress. Use the image ID for removal too. Several archives can share a build number.          |
| `light`, `fault`      | The physical light's colour, pulse and dimming, and any fault shown on the hub. See the [mainboard controls](../../hardware/boards/iasis/README.md#controls).                      |

The restore step reports installation and the media-key erase verdict separately. An explicit erase failure skips automatic setup.

For an `on_device` step, show the instructions in `error`. Earlier steps keep their outcomes.

An enrollment acknowledgement means the device accepted the request. `advance_setup` can offer enrollment before the agent knows whether a configuration is assigned. If none is assigned, the enrollment step fails.

A restore estimate is an optional UTC timestamp. For a batch, show the latest estimate only while every active restore or revive has a future estimate.

## Change the API

The [Rust types](src/lib.rs) define the messages. The [fixtures](fixtures) include snapshots and a separate diagnostics reply, whose raw status follows the [hub protocol](../protocol/README.md). After changing a message, regenerate the examples and run the client contract tests:

```sh
IASIS_FIXTURES=write cargo test --locked -p iasis-api
mise run //apps/macos:test
mise run //apps/linux:test
mise run //apps/windows:test
```
