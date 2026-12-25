# Host Tools

`iasis` controls the hubs connected to your computer. The agent, `iasisd`, runs in the background and handles USB, restore images and jobs for both the CLI and the [apps](../../apps/README.md). For USB internet sharing, keep `iasis-gateway` alongside it on Linux. On macOS, use the [installed app and its sharing helper](../../apps/macos/README.md#permissions).

## Install

The [macOS](../../apps/macos/README.md#install), [Linux](../../apps/linux/README.md#install) and [Windows](../../apps/windows/README.md#install) apps include the CLI and the agent. To use the tools without an app, [build them](#build).

## CLI

Run `iasis` to see each hub's ports and what they're doing. With multiple hubs, choose a name or serial from `iasis hub list`. Give it after the verb in `iasis hub` commands, or use `--hub` for a device or port. Names are case-insensitive. Use the serial when names match. With one hub, omit the selector.

```sh
iasis status --watch
iasis hub rename 0123456789ABCDEF "Bench A"
iasis port label 1 "Meters"
iasis hub show "Bench A"
iasis dfu 1 --hub "Bench A"
iasis port show 2 --hub "Bench A"
```

Add `-v` to `hub show` or `port show` for the evidence behind the details, such as PD contracts, USB paths and board temperatures. With `--watch`, `-v` reads it again every second.

`iasis dfu` follows a known ECID across ports and hubs. Without a starting ECID, it can confirm DFU only while the original connection and hub session last. If a device appears in DFU after the connection changes, the CLI reports what it saw and exits with status 1. Check the device before restoring it.

Restore ports 1 and 2 and shut down any restored Macs:

```sh
iasis restore 1,2 --hub "Bench A" --shutdown-macs on
```

With `--shutdown-macs on`, the hub keeps the port off when the Mac disconnects after a confirmed erase. Leave the cable unplugged for at least a second before connecting another device. If the port stays off, run `iasis port on 1` for port 1. Restoring power can start the Mac.

`restore` and `revive` prepare all selected devices before starting any jobs. If prompted, unlock the device and tap **Trust**, or put it into recovery on the same port. Press Control-C during preparation to cancel the selection. Identifying a device can put it into recovery or DFU.

The agent checks [host power limits per hub](../../hardware/boards/iasis/README.md#power) even with `--yes`. Check the host allowance with `iasis hub show -v`. If the selection needs more power, connect external power or try a smaller batch.

`restore` shows the devices, images and settings before asking you to confirm erasure. Use `--yes` to skip the question. Explicit language, region and enrollment choices require Advance Setup. Use `--advance-setup on` to enable it for this operation. The agent checks options before entering recovery.

The agent looks for each confirmed ECID even if the device moved. If any confirmed device can't start, the CLI reports why and exits with a nonzero status, including with `--detach`. Other devices continue independently.

The CLI follows the jobs it starts until they finish. Control-C stops following and leaves the jobs running. `--detach` prints the job IDs and returns at once. Use `iasis jobs` to list active and recent jobs, including those started by an app or the hub button. Run `iasis jobs follow 12 13` to follow them from another terminal.

While job 12 waits for an image, `iasis jobs cancel 12` withdraws the job. Other devices waiting for the same image continue. Once the worker takes the image, cancellation is refused. Check `iasis jobs show 12` for the result.

Iasis can retry the initial handoff through DFU or recovery. Once it asks the device to start installing, it can retry individual transfers within that session. If the connection can't be recovered, the operation fails. Check the device and the erase result before starting another restore.

If the agent restarts, use the same job IDs to check the results. The agent marks the interrupted step as unconfirmed and skips any remaining steps.

`iasis status` keeps the latest job result beside the device until it leaves the port or a new job starts. `iasis jobs` lists Restore and any automatic Advance Setup separately under one job ID. If setup fails after a successful restore, inspect the device's response with `iasis jobs show <id>` before retrying setup alone.

Installation and erase results are independent. A reported erase failure skips automatic setup.

Use `--latest` to download the newest signed release even if an older signed image is on hand. To see what you can download ahead of time:

```sh
iasis images releases Macmini9,1
iasis images download Macmini9,1
```

Run `iasis images` to see the queue and stored files. Use `iasis images cancel <id>` to stop a download or dismiss an error, and `iasis images retry <id>` to retry a failed transfer. A restore keeps any download it needs. Use `iasis images remove <id>` to delete a stored file once no restore is using it.

Inspect host defaults with `iasis settings`, or set them for the next batch:

```sh
iasis settings --advance-setup on --language en-AU --locale en_AU
```

Options given to `restore` or `advance-setup` apply to that operation.

`iasis supervision create` generates an identity when the host has none. `iasis supervision certificate <file>` saves the host's supervision certificate for an enrollment profile. `iasis supervision export <file>` backs up the identity with its private key in a password-protected PKCS #12 file, and `import` replaces it. On Linux, approve the export or import when prompted, or run it with `sudo`. On Windows, use a terminal opened as administrator.

### Port Power

`iasis status` shows how much of the hub's budget is reserved, including outstanding offers and estimated conversion losses. `iasis port show` gives the power available to the device. A hub with current monitors shows what its ports use in place of the reservation, with each port's share under `USED`.

Set a [policy](../../apps/README.md#port-power) for one or more ports. This example limits ports 1 and 2, favours port 3, supplies 12 V at up to 1.5 A from port 4 and then returns all 4 to automatic allocation.

```sh
iasis port policy 1,2 --limit 10
iasis port policy 3 --priority 30
iasis port policy 4 --supply 12 1.5
iasis port policy 1,2,3,4 --auto
```

Limits and priorities take 5-80 W per port and apply on PD IN. Supplies take 4.2-20 V in 0.02 V steps and 0.05-4 A in 0.05 A steps. Policies stay on the port when you unplug the device or turn the port off, until the hub restarts.

`--supply` drives the port without negotiation. Incorrect voltage can damage equipment, so the command asks first. Answer `always` to stop the CLI and the apps asking, or use `--yes`. Without a terminal it needs one or the other. `iasis port off 4` stops the output and `iasis port on 4` resumes it at the configured voltage. If other ports can't release enough power, the command fails and the previous setting stays in effect. A supply disabled by loss of input power stays off until you turn it on.

A preset stores every port's policy on the hub under a name. A hub holds 4.

```sh
iasis presets save Meters
iasis presets rename Meters Bench
iasis presets apply Charging
iasis presets boot Meters
iasis presets boot --none
iasis presets remove Meters
```

`save` stores the policies in effect, replacing a preset of that name. `apply` changes every port together, or none if the hub can't make room. `iasis presets` lists them with each port's policy.

The hub starts with its boot preset whenever it has power, with or without a host. Without one, every port starts on Automatic. A supply in the boot preset starts once the input can power it. `apply` asks as `--supply` does when the preset has a supply. `boot` asks its own question, and so does `save` when it replaces the boot preset with policies that include a supply. `iasis settings --confirm-supply on --confirm-boot-preset on` turns both questions back on.

To restart a device's connection, cycle its power:

```sh
iasis port cycle 1
```

Cycling interrupts USB and holds the port's reservation for the next start while the supply allows. Success means power returned. USB may still be absent.

### Scripts

`--json` prints the [agent's own messages](../api/README.md), so scripts and the apps read the same fields. With `--watch`, it prints each new state as one line. Without `--json`, `iasis status --watch` into a pipe prints a timestamped line each time a port or notice changes.

| Exit Status | Meaning                                    |
| ----------- | ------------------------------------------ |
| 0           | Done, and every followed job succeeded     |
| 1           | An error, or a followed job didn't succeed |
| 2           | The command line couldn't be parsed        |
| 130         | You stopped following with Control-C       |

## Save a Diagnostic Report

Run `iasis report` to save a dated log in the current folder. Use `iasis report <file>` to choose a path or `iasis report -` to write to stdout.

A report lists software versions, connected hubs and their devices, and a recent event log. It may include ECIDs and serial numbers.

Agent events use the host clock. Hub events have an estimated time and these fields:

| Field  | Meaning                                                |
| ------ | ------------------------------------------------------ |
| `boot` | ID for this boot of the hub                            |
| `up`   | Hub uptime at the event                                |
| `log`  | Position in the hub log. A gap indicates lost entries. |
| `read` | Delay between the estimated event time and the read    |
| `±`    | Uncertainty in the estimated time                      |

The agent keeps about 8 MiB of recent history, plus up to 3 MiB from before and after the latest error. To follow events live, open the newest log in the [state folder](#files) under `history/`.

## Files

| Host    | State Folder                                | Cache Folder                   |
| ------- | ------------------------------------------- | ------------------------------ |
| macOS   | `~/Library/Application Support/tools.iasis` | `~/Library/Caches/tools.iasis` |
| Linux   | `/var/lib/iasis`                            | `/var/cache/iasis`             |
| Windows | `%ProgramData%\Iasis\state`                 | `%ProgramData%\Iasis\cache`    |

The state folder holds settings, the supervision identity, recent operations under `jobs/` and diagnostic history. The cache holds IPSWs and per-job extraction files under `restores/`. Purging the Debian package deletes both directories. The Windows uninstaller keeps the state directory.

## Build

Install [mise](https://mise.jdx.dev/). On macOS install the Xcode command line tools first. On Windows, set the Rust host with `rustup set default-host x86_64-pc-windows-gnullvm` before installing the toolchain.

```sh
mise bootstrap packages apply
mise install
```

On Windows, run `mise run bootstrap` to install the CLANG64 build tools, then build in the MSYS2 CLANG64 shell. From the repo root:

```sh
mise run host:build
mise run host:test
```

The executables are in `target/release/`. The build bundles [IasisOS](../firmware/README.md) for `iasis hub update`. For a Debian package run `mise run //apps/linux:package`. For the Windows MSI run `mise run //apps/windows:package`.

To run a development agent, stop the installed agent first. On macOS turn off Iasis under **System Settings → General → Login Items & Extensions → Background App Activity**. Start `target/release/iasisd` and use `target/release/iasis` in another terminal. Set `IASIS_HOME` in both terminals to use a separate directory for state, cache and the [agent socket](../api/README.md).
