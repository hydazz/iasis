# Agent API

The app and CLI talk to `iasisd` over a local Unix socket on all 3 platforms. Use the same socket to write a client. **Anyone with access can erase connected devices.**

| Host    | Socket                                                     | Who Can Connect and Issue Commands                           |
| ------- | ---------------------------------------------------------- | ------------------------------------------------------------ |
| macOS   | `~/Library/Application Support/com.hydaz.Iasis/agent.sock` | The agent's user                                             |
| Linux   | `/run/iasis/agent.sock`                                    | Root, members of the `iasis` group and the active local user |
| Windows | `%ProgramData%\Iasis\cache\agent.sock`                     | Administrators and the active local user                     |

Setting `IASIS_HOME` moves the socket to `$IASIS_HOME/agent.sock`. On Linux the agent checks credentials after accepting a connection. Windows checks permissions when a client connects.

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
| `plan`, `restore`, `revive`, `advance_setup`          | Preview an installation, submit work and follow each device                   |
| `dfu`, `reboot`, `power`, `debug_usb`                 | Control a device or port                                                      |
| `rename`, `brightness`, `update`                      | Change hub settings or write firmware                                         |
| `catalog`, `releases`, `download`, `import`, `remove` | Find, fetch, import or remove an IPSW                                         |
| `sharing`, `import_supervision`, `export_supervision` | Configure USB internet sharing or transfer a supervision identity             |

Use the [request examples](fixtures/requests.json) and [reply examples](fixtures/replies.json) for field names and encodings. For `import` or `update` with a byte count, write exactly that many raw file bytes immediately after the newline. Read the reply before sending another request. The agent closes the connection if an upload is refused with bytes outstanding.

## Submit Work

1. Take the hub serial, session, port number, attachment generation and any ECID from the [state](fixtures/state.json) the user reviewed. These identify the physical devices even if someone unplugs one while a dialog is open.
2. Send `plan` before offering to erase. For each known model it reports the newest signed release and the newest eligible image already on the host. A null offer means the model is unknown. A catalog error is reported in `problem`.
3. Ask the user to confirm the devices and image choice. **Sending `restore` authorises erasure. There is no second prompt on the hub.** Set `latest` to fetch the newest signed release. An optional `after` object can request Mac shutdown or iPhone and iPad setup.
4. `restore`, `revive` and `advance_setup` reply with job IDs. Read `state.jobs` or send `watch` on any connection to follow them. The running agent retains active jobs and up to 64 completed jobs, including results for devices that have left. An empty list of IDs means no work started.

Restore, revive, DFU and reboot check the selection before acting. If a device has changed or is unavailable, refresh the state and selection before trying again. Standalone `advance_setup` validates each device independently, so one busy or disconnected device can fail while the others proceed.

## Read a Port

Hubs are identified by a 16-digit hexadecimal USB serial. Ports are numbered 1–5. Use the action flags on each port to enable controls. `restore` also covers revive. A port's `hint` describes what needs attention, and `needs` identifies an entry in the agent's `missing` list with instructions for fixing it.

| Field                 | What a Client Needs to Know                                                                                                                                                        |
| --------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `generation`, `ecid`  | The generation identifies the attachment. The ECID identifies an Apple device across mode changes.                                                                                 |
| `usb`, `mode`, `link` | What the host sees, the Apple USB mode and the link speed. A powered device can be absent from USB.                                                                                |
| `advance_setup`       | Setup steps left, including any the agent couldn't check. Enable Advance Setup if it lists a requested step. Empty means none are left. Null means setup is unavailable.           |
| `job`, `run`          | The hub reports the restore job. The agent records each step and its outcome in `run`. It keeps a successful run for 5 seconds or until the restart wait ends, whichever is later. |
| `awaiting`            | ID of an IPSW being fetched for this port. Match it to `images.fetch` for download progress. Use the image ID for removal too. Several archives can share a build number.          |
| `light`, `fault`      | The physical light's colour, pulse and dimming, and any fault shown on the hub. See the [mainboard controls](../../hardware/boards/iasis/README.md#controls).                      |

For an `on_device` step, show the instructions in `error`. Earlier steps keep their outcomes.

An enrollment acknowledgement means the device accepted the request. `advance_setup` can offer enrollment before the agent knows whether a configuration is assigned. If none is assigned, the enrollment step fails.

A restore estimate is an optional UTC timestamp. For a batch, show the latest estimate only while every active restore or revive has a future estimate.

## Change the API

The [Rust types](src/lib.rs) define the messages. The [fixtures](fixtures) include snapshots and a separate diagnostics reply, whose raw status follows the [hub protocol](../protocol/README.md). After changing a message, regenerate the examples and run the client contract tests:

```sh
IASIS_FIXTURES=write cargo test --locked -p iasis-api
mise run //apps/macos:test
```
