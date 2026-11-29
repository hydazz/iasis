# Iasis for macOS

The Mac app includes the host agent and command-line tools. See [Using Iasis](../README.md) to restore devices or configure a hub.

<img src="screenshot.webp" alt="Iasis macOS app" width="680">

## Install

Iasis runs on Apple silicon with macOS 26 or later. [Build the app](#build) in Xcode, or unzip a packaged `Iasis-<version>.zip` into Applications. To update an installed copy, replace it and open the new version.

Link the bundled command to make `iasis` available in Terminal.

```sh
sudo mkdir -p /usr/local/bin
sudo ln -sf /Applications/Iasis.app/Contents/Helpers/iasis /usr/local/bin/iasis
```

## Login Items

The first time you open Iasis, it registers `iasisd` with macOS. The agent runs in the background while you're logged in, including when the app is closed. To open the menu bar app at login too, turn on **Open at Login** in **Settings > General**.

To stop or re-enable the agent, open **System Settings > General > Login Items & Extensions** and change the Iasis switch under **Background App Activity**.

## Permissions

For USB internet sharing, allow Iasis to access the local network when prompted. You can change this in **System Settings > Privacy & Security > Local Network**.

If a port reports a packet capture permission error, open `Install ChmodBPF.pkg` from the Wireshark disk image. Log out and back in for the new permission to take effect. See [Wireshark's macOS installation guide](https://www.wireshark.org/docs/wsug_html_chunked/ChBuildInstallOSXInstall.html).

To stop Finder opening a window each time a device enters DFU or recovery, turn off **Open Finder for DFU and Recovery** in **Settings > General**. This setting applies even when Iasis is closed.

## Build

Open `Iasis.xcodeproj` in Xcode 27, or build and test from the repository root.

```sh
mise run //apps/macos:build
mise run //apps/macos:test
mise run //apps/macos:lint
```

A development build connects to a running agent. [Build the host tools](../../crates/iasis/README.md#build) and start `target/release/iasisd` before running the app in Xcode. If you already have the packaged app installed, turn off its agent in [Login Items](#login-items) first. Set `TEST_RUNNER_IASIS_LIVE_AGENT=1` to include the [agent socket](../../crates/api/README.md) in the test run.

Before archiving, run `mise run host:build` on the Mac you're building for. Xcode embeds the resulting host tools from `target/release` in the app's `Contents/Helpers` and the launch agent in `Contents/Library/LaunchAgents`.
