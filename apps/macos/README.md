# Iasis for macOS

Iasis lives in the menu bar and shows what is on every port of every connected hub. Opening its window puts it in the Dock with menus of its own; closing the window returns it to the menu bar.

## Install

Iasis needs macOS 26 or later on a Mac with Apple silicon. Download `Iasis-<version>.zip` from the [releases](https://github.com/hydazz/iasis/releases), open it and move Iasis to Applications.

The first time Iasis opens, it starts its agent, `iasisd`. macOS notes that Iasis can run in the background and runs the agent whenever you are logged in, whether or not the app is open. To have Iasis in the menu bar from login, turn on **Open at Login** in Settings > General. Turning Iasis off under Background App Activity in System Settings > General > Login Items & Extensions stops the agent.

To update, replace Iasis in Applications with the new version and open it. It restarts the agent from the new version.

The command-line tools are inside the app. To run `iasis` from a terminal, link it:

```sh
sudo mkdir -p /usr/local/bin
sudo ln -sf /Applications/Iasis.app/Contents/Helpers/iasis /usr/local/bin/iasis
```

## Menu bar

The cable dims when no hub is connected. A ring over its tail shows work under way, and a red mark means a hub or port needs attention.

The menu groups devices by hub, each under its physical port number with a line on what it is doing. Choose **Open Device** in its submenu to select the port and open its inspector in the Iasis window. Status and available actions update while the menu is open. If another device takes the same port, the old submenu’s actions become unavailable. New rows appear when you move off the highlighted item or reopen the menu.

## Window

Each row is a physical port. Its number takes the colour of the port’s light, followed by the device’s name. Beside the name is what the port is waiting for or the device needs: **Unlock to Identify Device** for an Apple device that answers the hub but stays off USB, **Not the DFU Port** on a Mac’s other connector, **Restarting**, **Waiting for Power** or **Waiting for Image**. Otherwise it shows the device’s state when it isn’t booted, such as DFU or Recovery. Hover over it for what to do. A new attachment reads _Identifying…_ until the agent learns its name. A device keeps its name while it restarts after a restore, a revive, Enter DFU or Restart, and a Mac keeps it when it leaves USB while still plugged in.

The end of each row has a place for each of internet sharing, the USB link, power from the hub’s supply and the operation, so nothing moves when one comes or goes. The cable’s tip is highlighted for USB 3. The last place shows an operation’s progress, or a mark when it failed or its outcome is unknown. A finished operation leaves no mark: the device is back and its port light is green.

Select devices and use the toolbar, the Device menu or a row’s context menu. **Restore…** is in the toolbar and the other actions are in its More menu. The context menu shows the actions that apply to every selected device, including selections across hubs. Empty and switched-off ports can’t be selected.

| Action        | What it does                                                                                            |
| ------------- | ------------------------------------------------------------------------------------------------------- |
| Enter DFU     | Signals the selected devices to enter DFU.                                                              |
| Restart       | Signals the selected devices to restart.                                                                |
| Revive        | Repairs the system and keeps the data.                                                                  |
| Restore       | Asks for confirmation, then erases the devices and reinstalls their system.                             |
| Advance Setup | Sets language and region, activates the selected iPhones and iPads, and requests enrollment if enabled. |

**Advance Setup** starts immediately when every selected device is eligible. Devices known to have finished Setup Assistant are excluded. In Settings > Restore, enable **Advance Setup After Erase** to run it automatically as well. Choose **Language** and **Region** by name. Each selection is saved immediately. **Try Enrollment** adds the enrollment request. Complete any required sign-in or **Partially Set Up** prompt on the device.

If the shared host-power limiter is active on a selected hub, Revive and Restore show a warning. You can cancel to change the power setup or continue. Before asking you to erase, Restore checks what Apple signs for each device. Where a downloaded image is older than the newest release, it offers both: download the newest, or use the one downloaded. Otherwise it says what each device gets and how much is to download. Restore is unavailable while any selected device cannot be restored.

A hub’s header shows what its screen shows: internet sharing while it is on, the host link and, on a power supply, the power allocated to its ports out of the available charging budget.

Clicking a device opens its inspector, headed by the device’s name and model identifier. Its operation follows, step by step, with what the device needs. Restore and Revive show the OS version and build, overall progress, the current stage and the estimated time remaining when available. Set Region shows the target region and language. A checkmark beside Request Enrollment means the device accepted the request. **Continue on Device** means the device or its management service must finish the step, and the inspector shows the reason. Below are the device’s state, serial number and ECID, then its port, USB link, power and internet sharing. You can also show or hide the inspector from the View menu or toolbar.

The status bar below the device list counts active restores and revives across all hubs. When each has a current estimate, it shows how long until the last one finishes. With several devices selected, the inspector counts down to the last of theirs. Image downloads appear on a separate line.

## Settings and Help

- **General** controls opening Iasis at login, USB internet sharing and whether Finder opens for devices in DFU or recovery.
- **Restore** sets the iPhone and iPad setup preferences and what happens after an erase. The supervision identity menu can copy the certificate fingerprint, export the certificate for an enrollment profile, or transfer the identity using a password-protected PKCS #12 archive. See [supervised iPhones and iPads](../../README.md#supervised-iphones-and-ipads).
- **Hubs** lets you rename a hub and adjust its lights. The hub keeps both settings when you move it. **Update to** installs the bundled IasisOS, as does Hub > Update IasisOS. The hub disconnects and its ports lose power briefly. Iasis waits for you to finish any restores before you can update. A hub with incompatible firmware has no usable ports until updated.
- **Images** lists restore images by device. **Add Image** downloads a signed release for a model or imports an IPSW, as does File > Add Restore Image. An image’s info button shows where it came from and every model it restores, and removes it. Right-click an image to show it in Finder or remove it.

Help > Indicator Lights explains the port and status lights.

### USB internet sharing

In Settings > General, turn on **Share Internet over USB**. Targets with a USB Ethernet interface can use the Mac’s internet connection. The inspector shows sharing errors on the affected port.

Allow Iasis to access the local network when macOS prompts. You can change this in System Settings > Privacy & Security > Local Network.

If a port reports a packet capture permission error, open `Install ChmodBPF.pkg` from the Wireshark disk image, then log out and back in. The package grants your account packet capture access on this Mac. [Wireshark’s macOS installation guide](https://www.wireshark.org/docs/wsug_html_chunked/ChBuildInstallOSXInstall.html).

## Build

Building needs Xcode 27. `Iasis.xcodeproj` builds and runs in Xcode on its own. A build run from Xcode carries no agent and leaves login items alone: it talks to whichever `iasisd` is running, or the menu shows Agent Not Running. To run an agent of your own, first turn the installed Iasis off under Background App Activity.

```sh
mise run //apps/macos:build     # the app, unsigned
mise run //apps/macos:test
mise run //apps/macos:lint      # unused Swift code and property lists
```

An archive embeds `iasisd`, `iasis` and `iasis-gateway` from `target/release` in `Contents/Helpers`, and the agent's launchd property list, `Config/com.hydaz.Iasis.agent.plist`, in `Contents/Library/LaunchAgents`. Before archiving in Xcode, run `mise run host:build`. They are built for the Mac's own architecture.

The app communicates with `iasisd` over the [agent socket](../../crates/api/README.md). Set `TEST_RUNNER_IASIS_LIVE_AGENT=1` when running the tests to check the connection to the local agent.
