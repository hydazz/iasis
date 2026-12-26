# Host Tools

`iasis` controls the hubs connected to your computer. The agent, `iasisd`, runs in the background and handles USB, restore images and jobs for both the CLI and the [apps](../../apps/README.md). For USB internet sharing, keep `iasis-gateway` alongside it on Linux. On macOS, use the [installed app and its sharing helper](../../apps/macos/README.md#permissions).

## Install

The [macOS](../../apps/macos/README.md#install), [Linux](../../apps/linux/README.md#install) and [Windows](../../apps/windows/README.md#install) apps include the CLI and the agent. To use the tools without an app, [build them](#build).

## CLI

Run `iasis` for a snapshot of all hubs or `iasis status --watch` for changes. When several hubs are connected, changes require a hub name or serial from `iasis hub list`. Names are case-insensitive. Use the serial if names match.

```sh
iasis hub rename 0123456789ABCDEF "Bench A"
iasis hub show "Bench A" -v
iasis port label 1 "Meters" --hub "Bench A"
iasis port show 2 --hub "Bench A" --watch
```

`hub show -v` and `port show -v` include PD contracts, USB paths and board diagnostics. With `--watch`, verbose output refreshes every second. The remaining examples assume 1 hub.

### Port Power

`iasis status` shows reserved power on Rev A, including outstanding offers and estimated conversion losses. Hubs with current monitors show measured usage, with each port's share under `USED`. Check `iasis port show` for the power available to the device.

[Limit and Priority](../../apps/README.md#power-policies) take 5-80 W per port and apply on external power. This example caps ports 1 and 2 at 10 W each, favours port 3 up to 30 W, then restores automatic allocation.

```sh
iasis port policy 1,2 --limit 10
iasis port policy 3 --priority 30
iasis port policy 1,2,3 --auto
```

`iasis port cycle 1` interrupts power and holds the port's reservation for restart while power allows. Success means power returned. USB enumeration can take longer or fail.

A self-powered device can stay on USB with port power off. Use `iasis port show 1 -v` to compare USB, CC and VBUS.

#### Power Supply

`iasis port policy 4 --supply 12 1.5` sets port 4 to 12 V with a 1.5 A limit. **The hub drives the port without negotiation.** An incorrect voltage can damage equipment. [Check the input requirements](../../apps/README.md#power-supply) before applying a setting.

The range is 4.2-20 V in 0.02 V steps and 0.05-4 A in 0.05 A steps. If the hub can't fund a change, the previous setting stays in effect.

`iasis port off 4` releases the reservation and retains the setting. `iasis port on 4` resumes it. After a loss of input power, a running supply stays off until explicitly enabled. Use `iasis port policy 4 --auto` to return to USB negotiation.

#### Presets

A hub holds 4 named sets of port policies. `save` captures all 5 policies, replacing any preset of the same name. `apply` changes them together or leaves them all unchanged. `boot` selects the policies for future starts, even without a host.

```sh
iasis presets save Bench
iasis port policy 1,2 --limit 10
iasis presets apply Bench
iasis presets boot Bench
iasis presets boot --none
```

`iasis presets` lists the policies and marks matching and boot presets. With no boot preset, every port starts on Automatic. A supply in the boot preset starts as soon as sufficient input power is available.

`--supply` and applying a preset with a manual supply share a confirmation preference. Choosing or overwriting a boot preset with a supply has a separate one. Use `--yes` for one command or answer `always` to stop both CLI and app prompts for that choice. Without a terminal, a command that would prompt needs `--yes`. To restore both prompts, run `iasis settings --confirm-supply on --confirm-boot-preset on`.

### Apple Devices

`iasis dfu 1` requests DFU on port 1. A known ECID follows the device across ports and hubs. Without an initial ECID, the CLI can confirm DFU only on the original connection and hub session. If either changes, check the device before restoring it.

`restore` erases the selected devices. `revive` attempts to repair them while preserving user data. For [Windows prerequisites](../../apps/windows/README.md#apple-devices) and [Mac connections](../../apps/README.md#restore-or-revive), see the app guides.

```sh
iasis restore 1,2 --shutdown-macs on
```

Both commands prepare the whole selection first. Preparation can restart a device into recovery or DFU. If prompted, unlock the device and tap **Trust**, or put it into recovery on the same port.

`restore` shows devices, images and settings before asking for confirmation. `--yes` skips that question. The [host power checks](../../hardware/boards/iasis/README.md#power) still apply. After confirmation the agent finds each device by ECID. If any device can't start, the CLI reports why and exits nonzero even with `--detach`. Other devices continue independently.

With `--shutdown-macs on`, the hub holds the port off as the Mac shuts down after a confirmed erase. Leave the cable unplugged for at least 1 second before connecting another device. Restoring power can start the Mac.

#### Jobs

Control-C during preparation cancels the selection. Once jobs start, Control-C only stops following them. `--detach` prints the job IDs and returns immediately.

```sh
iasis jobs
iasis jobs follow 12 13
iasis jobs show 12
```

`iasis jobs cancel 12` withdraws job 12 while it waits for an image. Other jobs sharing the download continue. Once the worker takes the image, cancellation is refused.

Iasis can retry the initial handoff and individual transfers during installation. After an agent restart, check the same job IDs. The interrupted step is unconfirmed and remaining steps are skipped.

Installation and erasure have separate results. A failed erase skips automatic setup. If only setup fails, retry `advance-setup` without repeating the restore.

#### Images and Setup

`restore` prefers a matching local image. Use `--latest` to prefer Apple's latest signed release. To download in advance, specify the model identifier.

```sh
iasis images releases Macmini9,1
iasis images download Macmini9,1
iasis images
```

If the catalog is offline, Iasis tries the newest matching [local image](../../apps/README.md#restore-images). Apple's signing service must still be reachable.

`iasis settings` shows the host defaults. Flags on `restore` or `advance-setup` affect only that operation. Language, region and enrollment options on a restore require Advance Setup. On macOS and Linux, `iasis settings --sharing on` enables [USB internet sharing](../../apps/README.md#usb-internet-sharing).

```sh
iasis settings --advance-setup on --language en-AU --locale en_AU
```

`iasis supervision create` generates an identity if the host has none. Use `iasis supervision certificate <file>` for an [enrollment profile](../../apps/README.md#supervision). `iasis supervision export <file>` includes the private key in a password-protected PKCS #12 backup. Import replaces the host identity. Private key export and import require administrator approval on Linux and an elevated terminal on Windows.

### Scripts

`iasis status --json` returns the [agent state](../api/README.md#read-a-port). Add `--watch` for 1 JSON object per update. Piped to another process, `iasis status --watch` prints timestamped port and notice changes.

| Exit Status | Meaning                                    |
| ----------- | ------------------------------------------ |
| 0           | Done, and every followed job succeeded     |
| 1           | An error, or a followed job didn't succeed |
| 2           | The command line couldn't be parsed        |
| 130         | You stopped following with Control-C       |

## Save a Diagnostic Report

Run `iasis report` to save a dated log in the current folder. Use `iasis report <file>` to choose a path or `iasis report -` to write to stdout.

A report lists software versions, connected hubs and their devices, and a recent event log. It may include ECIDs and serial numbers.

Agent events use the host clock. Hub events have an estimated time and the following fields.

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

On Windows, run `mise run bootstrap` to install the CLANG64 build tools, then build in the MSYS2 CLANG64 shell. Run these tasks from the repository root.

```sh
mise run host:build
mise run host:test
```

The executables are in `target/release/`. The build bundles [IasisOS](../firmware/README.md) for `iasis hub update`. For a Debian package run `mise run //apps/linux:package`. For the Windows MSI run `mise run //apps/windows:package`.

To run a development agent, stop the installed agent first. On macOS, disable Iasis in [Login Items](../../apps/macos/README.md#login-items). Start `target/release/iasisd` and use `target/release/iasis` in another terminal. Set `IASIS_HOME` in both terminals to use a separate directory for state, cache and the [agent socket](../api/README.md).
