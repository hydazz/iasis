# Host Tools

`iasis` controls the hubs connected to your computer. The background service, `iasisd`, handles USB, restore images and jobs for both the CLI and the [apps](../../apps/README.md). For USB internet sharing, keep `iasis-gateway` alongside the service on Linux. On macOS, use the [installed app and its sharing helper](../../apps/macos/README.md#permissions).

## Install

The [macOS](../../apps/macos/README.md#install), [Linux](../../apps/linux/README.md#install) and [Windows](../../apps/windows/README.md#install) apps include the CLI and the service. To use the tools without an app, [build them](#build).

## CLI

Run `iasis` to see the devices on each port. With several hubs connected, select one by name or by the serial from `iasis list`. Names are case-insensitive. Use the serial when names match.

```sh
iasis watch
iasis --serial 0123456789abcdef rename "Bench A"
iasis --hub "Bench A" dfu 1
iasis --hub "Bench A" ports --watch
```

`revive` keeps the device's data. **Restore erases the devices you confirm.** The CLI identifies the devices on the selected ports, which can restart a device into DFU or recovery. It shows each device's ECID and asks for confirmation. To restore the devices on ports 1 and 2 and shut down any restored Macs:

```sh
iasis --hub "Bench A" restore --ports 1,2 --shutdown-macs on
```

Use `--yes` for unattended erasure. When you confirm, the agent starts a separate job for each available ECID in the list, including devices that moved ports. It skips absent devices. Replacements and later arrivals receive no restore job.

The CLI prints job IDs and follows progress. Closing it leaves the jobs running. Use `iasis jobs` to list active and recent jobs, including those started by the app or hub button. To follow specific jobs from another terminal:

```sh
iasis jobs 12,13 --watch
```

Jobs include the device name and hardware serial when known. The running agent retains recent results after a device disconnects. Each restore reports the installation result and the device's erase verdict separately. A device can report a successful installation and a failed erase. An explicit erase failure skips automatic setup. “No erase checkpoint reported” means the device supplied no erase verdict.

Use `--latest` to download the newest signed release even if an older signed image is on hand. To see what you can download ahead of time:

```sh
iasis images releases Macmini9,1
iasis images fetch Macmini9,1
```

Run `iasis settings` to see the host's restore defaults. To change them, pass the corresponding options:

```sh
iasis settings --advance-setup on --language en-AU --locale en_AU
```

Options given to `restore` or `advance-setup` apply to that operation.

`iasis supervision certificate <file>` saves the host's supervision certificate for an enrollment profile. `iasis supervision export <file>` backs up the identity with its private key in a password-protected PKCS #12 file, and `import` replaces it. On Linux, approve the export or import when prompted, or run it with `sudo`. On Windows, use a terminal opened as administrator.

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

Settings, the supervision identity and diagnostic history live in the state folder. The cache holds IPSWs. Allow room for an extracted image per active restore. `restores/` in the cache holds temporary files for active restores. Purging the Debian package deletes both directories. The Windows uninstaller keeps the state directory.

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

The executables are in `target/release/`. The build bundles [IasisOS](../firmware/README.md) for `iasis update`. For a Debian package run `mise run //apps/linux:package`. For the Windows MSI run `mise run //apps/windows:package`.

To run a development agent, stop the installed agent first. On macOS turn off Iasis under **System Settings → General → Login Items & Extensions → Background App Activity**. Start `target/release/iasisd` and use `target/release/iasis` in another terminal. Set `IASIS_HOME` in both terminals to use a separate directory for state, cache and the [agent socket](../api/README.md).
