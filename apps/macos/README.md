# Iasis for macOS

The [Mac app](../README.md) bundles the agent and CLI.

<img src="screenshot.webp" alt="Iasis on macOS showing 2 hubs and the MacBook Air on port 2 of Repair Bench" width="1000">

## Install

Iasis runs on Apple silicon with macOS 26 or later. [Build the app](#build) in Xcode, or unzip a packaged `Iasis-<version>.zip` into Applications.

Automatic update checks wait until device operations finish. A manual update during a job asks before interrupting it.

When replacing the app from a ZIP, finish any jobs and quit Iasis first. Opening the new copy starts its matching agent.

Link the bundled command to make `iasis` available in Terminal.

```sh
sudo mkdir -p /usr/local/bin
sudo ln -sf /Applications/Iasis.app/Contents/Helpers/iasis /usr/local/bin/iasis
```

## Login Items

Closing the last window leaves Iasis in the menu bar. **Open at Login** in **Settings > General** starts it there when you sign in.

The agent (`iasisd`) starts the first time you open Iasis and keeps running after you quit, until you log out.

To stop or re-enable the agent, change the Iasis switch under **System Settings > General > Login Items & Extensions > Background App Activity**.

## Permissions

USB internet sharing requires administrator approval on first use. If you dismissed the approval prompt, **Open Login Items…** takes you to **Background App Activity**.

Internet access and the Mac's DNS server work with **Local Network** permission off. For other LAN services, enable Iasis in **System Settings > Privacy & Security > Local Network**.

To stop Finder opening a window each time a device enters DFU or recovery, turn off **Open Finder for DFU & Recovery** in **Settings > General**. This setting applies even when Iasis is closed.

## Build

Open `Iasis.xcodeproj` in Xcode 27, or build and test from the repository root.

```sh
mise run //apps/macos:build
mise run //apps/macos:test
mise run //apps/macos:lint
```

A development build connects to a running agent. [Build the host tools](../../crates/iasis/README.md#build) and start `target/release/iasisd` before running the app in Xcode. If you already have the packaged app installed, turn off its agent in [Login Items](#login-items) first. Set `TEST_RUNNER_IASIS_LIVE_AGENT=1` to include the [agent socket](../../crates/api/README.md) in the test run.

Before archiving, run `mise run host:build` on the build Mac. Xcode signs and embeds the tools from `target/release` alongside the launch agent and sharing daemon plists.
