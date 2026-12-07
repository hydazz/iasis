# Iasis for macOS

The [Mac app](../README.md) bundles the host agent and CLI.

<img src="screenshot.webp" alt="Iasis macOS app" width="680">

## Install

Iasis runs on Apple silicon with macOS 26 or later. [Build the app](#build) in Xcode, or unzip a packaged `Iasis-<version>.zip` into Applications.

Choose **Iasis > Check for Updates…**, or turn on **Automatically Check for Updates** in **Settings > General**. Automatic checks wait while device operations are active. If you choose to install an update while a job is running, Iasis asks before interrupting it.

For a manual update, finish any device operations, quit Iasis, replace it in Applications and open the new copy. The app starts its matching agent.

Link the bundled command to make `iasis` available in Terminal.

```sh
sudo mkdir -p /usr/local/bin
sudo ln -sf /Applications/Iasis.app/Contents/Helpers/iasis /usr/local/bin/iasis
```

## Login Items

Opening Iasis shows the Devices window. Iasis appears in the Dock while any app window is open, including when minimised or hidden. After you close the last window, choose **Open Iasis** from the menu bar to reopen it.

Choose **Quit** from the menu bar to exit the app. The `iasisd` agent starts the first time you open Iasis and continues running while you're logged in, including after you quit the app.

To start Iasis in the menu bar when you log in, turn on **Open at Login** in **Settings > General**.

To stop or re-enable the agent, open **System Settings > General > Login Items & Extensions** and change the Iasis switch under **Background App Activity**.

## Permissions

USB internet sharing needs administrator approval on first use. Choose **Options > Allow** in the **Background Items Added** notification. If you dismissed it, choose **Open Login Items…** in Iasis and enable Iasis under **Background App Activity**.

Internet access and the Mac's DNS server work with **Local Network** permission off. For other LAN services, enable Iasis in **System Settings > Privacy & Security > Local Network**.

To stop Finder opening a window each time a device enters DFU or recovery, turn off **Open Finder for DFU and Recovery** in **Settings > General**. This setting applies even when Iasis is closed.

## Build

Open `Iasis.xcodeproj` in Xcode 27, or build and test from the repository root.

```sh
mise run //apps/macos:build
mise run //apps/macos:test
mise run //apps/macos:lint
```

A development build connects to a running agent. [Build the host tools](../../crates/iasis/README.md#build) and start `target/release/iasisd` before running the app in Xcode. If you already have the packaged app installed, turn off its agent in [Login Items](#login-items) first. Set `TEST_RUNNER_IASIS_LIVE_AGENT=1` to include the [agent socket](../../crates/api/README.md) in the test run.

Before archiving, run `mise run host:build` on the build Mac. Xcode signs and embeds the tools from `target/release` alongside the launch agent and sharing daemon plists.
