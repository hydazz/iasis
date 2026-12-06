# Iasis for Linux

Iasis for Linux restores devices and configures hubs from a GTK desktop. The Debian package includes the app, the agent and the CLI. See [Using Iasis](../README.md) for the controls.

## Install

Install the `.deb` for your architecture (amd64 or arm64) on Debian 13 or Ubuntu 26.04. From the directory containing the download:

```sh
sudo apt install ./iasis_*.deb
```

Open **Iasis** from your apps. The `iasisd` system service starts at boot and runs whether or not the app is open. To open the app at login, turn on **Open at Login** in **Preferences > General**.

With a system tray, closing the window leaves Iasis in the tray. GNOME needs an AppIndicator extension for the tray, which Ubuntu includes. Without a tray, closing the window quits the app.

For CLI access over SSH, add your account to the `iasis` group and sign in again:

```sh
sudo usermod -aG iasis "$USER"
```

Members can erase attached devices.

## USB Internet Sharing

The kernel's `cdc_ncm` driver must recognise the attached Mac. The M5 MacBook Air works with Ubuntu 26.04's `linux-oem-26.04b` kernel. The M1 Air needs support for USB ID `05ac:1903`. On iPhones and iPads, stock usbmuxd 1.1.1 lacks the [USB Ethernet mode](https://github.com/libimobiledevice/usbmuxd/issues/205) needed for sharing.

## Build

From the repository root on Debian or Ubuntu:

```sh
mise run //apps/linux:test
mise run //apps/linux:lint
mise run //apps/linux:package
```

The package task builds the [host tools](../../crates/iasis/README.md#build) and writes `target/debian/iasis_<version>_<arch>.deb`. Use `mise run //apps/linux:run` to launch the app against the installed agent. Set `IASIS_HOME` to use a development agent.
