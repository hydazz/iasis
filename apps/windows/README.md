# Iasis for Windows

The x64 MSI includes the [desktop app](../README.md), CLI and Windows service.

## Install

Run `Iasis-<version>-x64.msi`, then open **Iasis** from Start. The installer puts `iasis` on your PATH and starts the `iasisd` service at boot. Administrators and the user signed in at the computer can control the hubs.

Closing the window leaves Iasis in the notification area. To start it there when you sign in, turn on **Open at Sign-In** in **Settings > General**. Run the new MSI to update.

Service logs and app errors appear in the Application event log under **Iasis**.

## Apple Devices

Restoring, reviving or setting up an iPhone or iPad requires a signed-in Windows session with [Apple Devices](https://apps.microsoft.com/detail/9NP83LWLPZ9K) open. Macs don't need it.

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
