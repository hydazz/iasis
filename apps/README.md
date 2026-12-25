# Using Iasis

Select a port to inspect its device in **Devices** or change its supply in **Power**. A label belongs to the port. The status beside a device name follows the attachment.

Select the hub's name to see its inputs, budget and [settings](#hub-details-and-port-labels). On Linux, **Settings** is called **Preferences**.

The same ports stay selected as devices restart or disconnect. Use **Actions** or right-click the selection to control them. Power commands can include empty ports. Device commands skip them. **Enter DFU** also skips devices already in DFU. The command count shows how many targets will be affected.

## Install

| Host                                 | Install                                                                  |
| ------------------------------------ | ------------------------------------------------------------------------ |
| Apple silicon Mac, macOS 26 or later | [Mac app and command-line tools](macos/README.md#install)                |
| Debian 13 or Ubuntu 26.04            | [Linux app, command-line tools and service](linux/README.md#install)     |
| Windows                              | [Windows app, command-line tools and service](windows/README.md#install) |

## Restore or Revive

Select the devices, then choose **Restore…** or **Revive** from **Actions**. Jobs run in the agent and continue when the app closes.

Mac restores and revives require Apple silicon. Connect the Mac's [DFU port](https://support.apple.com/en-us/120694). For an Intel Mac with the T2 chip, follow [Apple's firmware recovery procedure](https://support.apple.com/en-us/108900). Restoring its firmware erases the Mac and requires a separate macOS installation.

**Restore** and **Revive** check [host power limits](../hardware/boards/iasis/README.md#power) on each hub before preparing devices. If a selection needs more power, connect external power or try a smaller batch.

If you see **Power limit reached**, check for amber ports waiting for power. The warning can stay visible for 30 seconds after power returns while the hub checks that the supply is stable.

Iasis prepares the whole selection together. If a device asks for trust, unlock it and tap **Trust** to let Iasis enter recovery automatically. You can also put it into recovery yourself on the same port. Recovery and DFU don't need trust.

**Cancel** stops preparation for the entire selection. It doesn't undo pairing or restart a device that already entered recovery or DFU.

Once all devices are ready, **Revive** starts immediately. **Restore** asks you to confirm erasure. If an already downloaded image differs from the latest signed release, choose the software first. For a mixed batch, **Prefer Local** uses downloaded images where possible. **Prefer Latest** uses the latest signed release for each device where available.

Iasis keeps the selected builds and setup options with the plan. It finds each confirmed device by ECID, reports any that are missing and starts each restore independently.

A tick stays on the port until the device leaves or another job starts. **Details** shows each operation's result, including the installed version after a restore and any device error. To see the steps behind a result, select a device and choose **Actions > Show in Activity**.

Open **Activity** from the toolbar, menu bar or system tray to compare progress and time estimates across a batch. Jobs stay in start order as they finish. Recent results survive a device disconnect or agent restart. While a job waits for an image, **Cancel Job** withdraws just that job. Once installation work starts, the job can no longer be cancelled.

If the hub disconnects, reconnect the host cable and leave the devices in place. Iasis can retry entry into DFU or recovery and recover interrupted transfers within a restore. Once it asks the device to start installing, it won't start another installation automatically. If the job fails or the agent stops, check **Activity** and the device before trying again.

If Iasis can't open a session with a connected device, reconnect it and try again. Check for an unlock or trust prompt on the device.

If **Restore…** is unavailable after an interruption, use the buttons on the [iPhone](https://support.apple.com/en-us/118106) or [iPad](https://support.apple.com/en-us/108925) to enter recovery mode, then choose **Restore…** in Iasis.

**Settings > Restore** sets the defaults for the app, [CLI](../crates/iasis/README.md#cli) and [hub button](../hardware/boards/iasis/README.md#controls). The button prefers local IPSWs. To power off restored Macs, enable **After Erasing a Mac > Shut Down**.

After a confirmed erase, the hub stops charging the Mac as it shuts down. Leave the cable unplugged for at least a second before connecting another device. Reconnecting power or restarting the hub can start the Mac.

## Port Power

A bolt means the hub has switched power to the port. A circled bolt marks a manual supply. A slashed bolt means power is off. A clock means the port is enabled and waiting for power. A triangle marks a fault. Select the port for details.

Use **Actions** or right-click to switch selected ports, including empty ports and ports feeding another hub. Turning off a hub's upstream port disconnects everything behind it from this host. A port stays off until you turn it on or restart the hub. Select a single faulted port to **Retry Power**.

**Cycle Power** briefly removes power from a connected device and starts the connection again. This can interrupt USB or wake a Mac. Wait for active jobs to finish. On macOS and Windows you can also cycle an eligible device from the menu bar or system tray.

**Restart** asks a supported Apple device to restart.

The hub header shows power against the budget. A hub that measures current shows what its ports use. Rev A shows what's reserved, including outstanding offers and estimated conversion losses. Even at full reservation, the hub can make room for another device by lowering offers or renegotiating existing contracts.

In **Power**, each row shows the port's measured power. On Rev A it shows voltage and current for the PD contract, USB-C advertisement or manual setting. The manual setting stays visible while the port is off. **Details** shows the measured voltage and reservation, with current and power where the hub measures them.

A device's **USB Link** is the current connection. In **Cable Details**, **USB Rating** shows the signalling rate per lane reported by the cable marker, when known. **Rated Current** is the cable's capacity.

Each port keeps its policy until the hub restarts, including while switched off. **Limit** and **Priority** apply only on PD IN. On host power, the ports share the [host allowance](../hardware/boards/iasis/README.md#power). Eject mounted drives before connecting PD IN. Switching feeds can disconnect USB devices.

Select one or more ports in **Power** and change the policy in **Details**, or use the [CLI](../crates/iasis/README.md#port-power).

- **Automatic** shares power according to demand.
- **Limit** caps the power on offer.
- **Priority** favours the port up to a target when devices compete. Spare power can take it above the target.
- **Power Supply** outputs 4.2-20 V with a current limit of 0.05-4 A.

**Power Supply** drives the connector without CC or PD negotiation. Incorrect voltage can damage equipment, so the app asks before a port becomes a supply. Tell it not to ask again and the CLI stops asking too. The arrows adjust voltage by 0.1 V and current by 0.05 A. You can type voltages in 0.02 V increments. Choose **Apply** to change the output, including the setting a disabled port will use when you turn it on. Turning power off releases the reservation and keeps the setting. **Cycle Power** restarts the output at that setting. If the input can no longer support the output, the hub turns it off and waits for you to turn it back on.

Restarting the hub, including a firmware update, returns all ports to **Automatic** or to the [boot preset](#presets).

The light turns cyan while the supply runs. A connected USB device can still appear by name. Device commands are unavailable in this mode.

For outputs up to 9 V, use a 9, 12, 15 or 20 V PD IN profile. Higher outputs require 15 or 20 V in. Other devices may charge more slowly to make room for the supply. If it can't cover the setpoint, the previous setting stays in effect. Reduce another port's limit or use a larger supply.

If input power falls too far, the affected supply turns off and keeps its setting. Turn it back on when power returns. A sustained drop below 3.5 V after startup trips the port. Check the load before retrying.

**Details** compares measured voltage with the setpoint. A low reading can indicate current limiting. Rev A doesn't measure current.

### Presets

**Presets** in the hub's [**Details**](#hub-details-and-port-labels) stores every port's policy on the hub under a name. A hub holds 4. Select a preset to see what it gives each port. **Add** stores the policies in effect under the name you type, replacing a preset of that name. **Apply** changes every port together, or none if the hub can't make room. A check marks the preset the ports match. Press Return or use the context menu to rename a preset. **Overwrite** in that menu stores the policies in effect in it.

The hub starts with its **Boot Preset** whenever it has power, with or without a host. A supply in it starts once the input can power it. The app asks before you choose a boot preset that has a supply, separately from the question for **Power Supply**.

### Power Timeline

Select a port in **Power** and choose **Power Timeline** to record its voltage at about 100 samples per second. A hub that measures current adds that trace on its own axis. Select a label above the trace to open **Events**. Nearby changes share a label. Select an event to mark its time on the trace, or point at the trace to read it independently.

The hub records output changes with the voltage samples. USB and setting changes are timed when the agent sees them. A brief change between observations can be missed. The live reading averages up to 250 ms of samples from the same output. **Voltage** in **Details** refreshes about once per second and on a change of output or a fault.

**Stop** keeps the recording, and **Start** clears it for a new one. **Export CSV…** saves everything since **Start**, up to about an hour. Closing the window discards the recording.

## Restore Images

Iasis downloads signed IPSWs from Apple as needed and verifies their SHA-256. Open **Restore Images** from the toolbar or **Window** menu on macOS, the main menu on Linux or the **…** menu on Windows. Use **+** to **Download…** or **Import…** images, or drop IPSW files into the window.

Connected models appear first. Search by name or model identifier, then use the download button beside each signed release you want. The picker stays open while downloads run one at a time. A checkmark means you have that exact file. Several models can share an image, and different images can have the same build number.

You can cancel a queued or active download and retry a failed transfer in **Restore Images**. A restore keeps any download it needs.

**Get Info** lists the models an image supports. Both lists show model identifiers beside duplicate names. You can search by identifier even when it's hidden.

Allow about 26 GB for a Mac IPSW or 11 GB for an iPad IPSW, plus extraction space per concurrent restore. Images live in the [host cache](../crates/iasis/README.md#files). **Remove Image** is available once all jobs using an image finish.

If the catalog is offline, Iasis tries the newest matching local IPSW. Apple's signing service must still be reachable. Iasis keeps shared images when one model loses signing support.

## iPhone & iPad Setup

Set the language and region in **Settings > Restore**. Enable **Request Enrollment** for devices assigned an Automated Device Enrollment profile.

Choose **Advance Setup** from the selection's context menu, or enable **Advance Setup After Erase** to run it after each restore. Iasis applies any outstanding language and region choices, activates the device and requests enrollment if enabled.

After installation, each device stays on **Restarting** until Setup Assistant starts. This can take several minutes. USB internet sharing can resume during this step. With automatic setup off, Iasis only checks startup over an existing trusted connection.

If Iasis can't confirm startup, check the device for Hello. You can run **Advance Setup** once it appears. If you see **iPad Partially Set Up**, choose **Continue with Partial Set-Up** to keep the current setup.

If prompted, unlock the device and tap **Trust**. Other devices can continue with setup.

**Restore** and **Advance Setup** have separate results. If setup stops after a successful restore, finish on the device or run **Advance Setup** again. You don't need to repeat the restore. Some setup screens may remain even after the requested work completes.

Activation uses the host's internet connection. Enrollment needs connectivity on the device over Wi-Fi or [USB internet sharing](#usb-internet-sharing).

## Supervision

A supervised iPhone or iPad can trust this host automatically if its enrollment profile includes the host's supervision certificate.

1. In **Settings > Restore > Supervision**, open the identity menu and choose **Create Identity**, or **Import…** to use another host's. Then choose **Export…** and save the certificate (`.cer`).
2. Add it to the Automated Device Enrollment profile as a supervising host certificate. In Intune, under **Sync with computers**, choose **Allow Apple Configurator by certificate**.
3. Enroll the devices with that profile. For an already enrolled device, tap **Trust** if prompted, then erase and enroll it again to apply the new certificate.

To back up the identity or use it on another host, export the certificate **and private key** as a password-protected `.p12` file. Choose **Import…** on the receiving host to replace its identity. On Linux and Windows, exporting the private key and importing need an administrator's approval. Anyone with the file and password can pair with devices that trust that certificate.

## USB Internet Sharing

On macOS or Linux, enable **Share Internet over USB** in **Settings > General**, or run `iasis settings --sharing on`. macOS requires [helper approval](macos/README.md#permissions). On Linux, [device support depends on the USB driver](linux/README.md#usb-internet-sharing).

The network icon on the hub and in the app means the host is ready to share. Check **Internet Sharing** in **Details** or run `iasis port show` to see which ports are sharing.

Sharing resumes after a device restarts and keeps the host awake while a port is sharing.

## Save a Diagnostic Report

Choose **Save Diagnostic Report…** from the **Help** menu on a Mac, the main menu on Linux or the toolbar's **…** menu on Windows. From the command line, run [`iasis report`](../crates/iasis/README.md#save-a-diagnostic-report).

## Hub Details and Port Labels

To label a port, select it and choose **Actions > Edit Port Label…**. The hub stores the label, whatever is connected.

Select the hub's name to open **Details**. Set its name and LED brightness here. Both are stored on the hub. **Power** shows what the hub gets from its power supply, or how much current the ports share on host power. **About** shows the serial number, hardware version and installed IasisOS version. The hardware version is unknown if the agent cannot read the hub.

Choose **Update Available** beside the hub's name to open **Details**. Choose **Update IasisOS…** to review and confirm the update.

An update cuts power and USB to every port, including downstream hubs. It turns off manual supplies and restarts all ports enabled on **Automatic**, or on the boot preset. Finish transfers and jobs first. Iasis refuses updates that would interrupt known device work on the hub or a connected Iasis below it.
