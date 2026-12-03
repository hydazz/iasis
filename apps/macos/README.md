# Iasis for macOS

The Mac app includes the host agent and command-line tools. See [Using Iasis](../README.md) to restore devices or configure a hub.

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

The first time you open Iasis, it registers `iasisd` with macOS. The agent runs in the background while you're logged in, including when the app is closed. To open the menu bar app at login too, turn on **Open at Login** in **Settings > General**.

To stop or re-enable the agent, open **System Settings > General > Login Items & Extensions** and change the Iasis switch under **Background App Activity**.

## Permissions

The first time you turn on USB internet sharing, macOS asks for administrator approval to run the Iasis sharing helper. The helper needs privileged access to send and receive packets on each device’s USB network interface so the device can get online through your Mac.

Choose **Options > Allow** in the **Background Items Added** notification and authenticate. If the notification is gone, choose **Open Login Items…** in Iasis and allow Iasis under **Background App Activity**.

Devices can reach the internet and use the Mac's DNS server without local network access. To reach other servers on the local network, allow Iasis in **System Settings > Privacy & Security > Local Network** or choose **Allow** when prompted.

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
