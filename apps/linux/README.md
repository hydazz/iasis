# Iasis for Linux

The Debian package includes the [desktop app](../README.md), CLI and system service.

<img src="screenshot.webp" alt="Iasis on Linux showing 2 hubs and the MacBook Air on port 2 of Repair Bench" width="1000">

## Install

On Debian 13 or Ubuntu 26.04, install the downloaded `.deb` for your architecture (amd64 or arm64).

```sh
sudo apt install ./iasis_*.deb
```

`iasisd` starts at boot. To start the desktop app at login, enable **Preferences > General > Open at Login**.

After installing, upgrading or removing the package, reconnect the hub to apply the current USB and network rules. If a previous version reserved an Apple device on another hub, reconnect that device too.

The package reserves Apple targets on Iasis ports for `iasisd`, including targets behind downstream hubs. Linux assigns ownership at attachment. If an Apple device connects before Iasis identifies the hub, reconnect the device once the hub appears. Development agents need the same udev rules.

Closing the last window quits the app unless a system tray is available. GNOME needs an AppIndicator extension for the tray. Ubuntu includes it.

For CLI access over SSH, add your account to the `iasis` group and sign in again. Members can erase attached devices.

```sh
sudo usermod -aG iasis "$USER"
```

## USB Internet Sharing

The kernel's `cdc_ncm` driver must recognise the attached Mac. The M5 MacBook Air works with Ubuntu 26.04's `linux-oem-26.04b` kernel. The M1 Air needs support for USB ID `05ac:1903`.

## Build

Run these tasks from the repository root on Debian or Ubuntu.

```sh
mise run //apps/linux:test
mise run //apps/linux:lint
mise run //apps/linux:package
```

The package task builds the [host tools](../../crates/iasis/README.md#build) and writes `target/debian/iasis_<version>_<arch>.deb`. Use `mise run //apps/linux:run` to launch the app against the installed agent. Set `IASIS_HOME` to use a development agent.
