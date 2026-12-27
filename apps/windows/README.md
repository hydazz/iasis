# Iasis for Windows

The x64 MSI includes the [desktop app](../README.md), CLI and Windows service.

<img src="screenshot.webp" alt="Iasis on Windows showing 2 hubs and the MacBook Air on port 2 of Repair Bench" width="1000">

## Install

Install or update with `Iasis-<version>-x64.msi`. The installer adds `iasis` to PATH. The `iasisd` service starts at boot. Administrators and the user signed in at the computer can control the hubs.

Closing the window leaves Iasis in the notification area. **Open at Sign-In** in **Settings > General** starts it there when you sign in.

Service logs and app errors appear in the Application event log under **Iasis**.

## Apple Devices

For iPhone or iPad restores, revives and setup, keep [Apple Devices](https://apps.microsoft.com/detail/9NP83LWLPZ9K) running in the signed-in session. Iasis needs its service to confirm startup even when the device starts in DFU or recovery. Macs don't need it.

If **Waiting for USB Driver** persists, choose **Check Windows Update** in **Details** and install the Apple USB drivers.

Windows hosts don't support [USB internet sharing](../README.md#usb-internet-sharing).

## Build

Build the [host tools](../../crates/iasis/README.md#build) first so the installer can include them. Then, from the repository root:

```sh
mise run //apps/windows:test
mise run //apps/windows:lint
mise run //apps/windows:package
```

The installer is written to `apps/windows/build/Iasis-<version>-x64.msi`. Use `mise run //apps/windows:run` to launch the app against the installed agent. Set `IASIS_HOME` to use a development agent.
