# Iasis for Linux

The Debian package includes the [desktop app](../README.md), CLI and system service.

## Install

Install the `.deb` for your architecture (amd64 or arm64) on Debian 13 or Ubuntu 26.04. From the directory containing the download:

```sh
sudo apt install ./iasis_*.deb
```

`iasisd` starts at boot. To start the desktop app at login, enable **Preferences > General > Open at Login**.

After installing, upgrading or removing the package, reconnect the Iasis hub to apply the current USB and network rules. If a previous version reserved an Apple device on another hub, reconnect that device too.

The package reserves Apple targets on Iasis's 5 external ports for `iasisd`, including targets connected through a downstream hub. If an Apple device enumerates before Iasis can identify the hub, reconnect that device after the hub appears in Iasis. Linux decides ownership when the USB device is attached. The package's udev rules are also required when running a development agent.

With a system tray, closing the window leaves Iasis in the tray. GNOME needs an AppIndicator extension for the tray, which Ubuntu includes. Without a tray, closing the window quits the app.

For CLI access over SSH, add your account to the `iasis` group and sign in again:

```sh
sudo usermod -aG iasis "$USER"
```

Members can erase attached devices.

## USB Internet Sharing

The kernel's `cdc_ncm` driver must recognise the attached Mac. The M5 MacBook Air works with Ubuntu 26.04's `linux-oem-26.04b` kernel. The M1 Air needs support for USB ID `05ac:1903`.

## Build

From the repository root on Debian or Ubuntu:

```sh
mise run //apps/linux:test
mise run //apps/linux:lint
mise run //apps/linux:package
```

The package task builds the [host tools](../../crates/iasis/README.md#build) and writes `target/debian/iasis_<version>_<arch>.deb`. Use `mise run //apps/linux:run` to launch the app against the installed agent. Set `IASIS_HOME` to use a development agent.
