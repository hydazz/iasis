# Using Iasis

The app manages restores across connected hubs. Jobs run in the host agent and continue when the app closes. On Linux, **Settings** is called **Preferences**.

## Install

| Host                                 | Install                                                                  |
| ------------------------------------ | ------------------------------------------------------------------------ |
| Apple silicon Mac, macOS 26 or later | [Mac app and command-line tools](macos/README.md#install)                |
| Debian 13 or Ubuntu 26.04            | [Linux app, command-line tools and service](linux/README.md#install)     |
| Windows                              | [Windows app, command-line tools and service](windows/README.md#install) |

## Restore or Revive

Select devices by hub and port, then choose **Restore…** or **Revive** from **Actions** in the toolbar or from the selection's context menu.

Mac restores and revives require Apple silicon. Connect the Mac's [DFU port](https://support.apple.com/en-us/120694). For an Intel Mac with the T2 chip, follow [Apple's firmware recovery procedure](https://support.apple.com/en-us/108900). Restoring its firmware erases the Mac and requires a separate macOS installation.

**Restore** and **Revive** check [host power limits](../hardware/boards/iasis/README.md#power) on each hub before preparing devices. If a selection needs more power, connect external power or try a smaller batch.

If you see **Power Limit Reached**, check for amber ports waiting for power. The warning can stay visible for 30 seconds after power returns while the hub checks that the supply is stable.

Iasis prepares the whole selection together. If a device asks for trust, unlock it and tap **Trust** to let Iasis enter recovery automatically. You can also put it into recovery yourself on the same port. Recovery and DFU don't need trust.

**Cancel** stops preparation for the entire selection. It doesn't undo pairing or restart a device that already entered recovery or DFU.

Once all devices are ready, **Revive** starts immediately. **Restore** asks you to confirm erasure. If an already downloaded image differs from the latest signed release, choose the software first. For a mixed batch, **Prefer Local** uses downloaded images where possible. **Prefer Latest** uses the latest signed release for each device where available.

Iasis keeps the selected builds and setup options with the plan. It finds each confirmed device by ECID, reports any that are missing and starts each restore independently.

A tick stays on the port until the device leaves or another job starts. **Details** shows each operation's result, including the installed version after a restore and any device error. To see the steps behind a result, select a device and choose **Actions > Show in Activity**.

**Activity** keeps recent jobs after devices disconnect or the agent restarts. Open it from the toolbar, menu bar or system tray. Choose **Restores** to see only erase and reinstall jobs. While a job waits for an image, **Cancel Job** withdraws just that job. Once installation work starts, the job can no longer be cancelled.

If the hub disconnects, reconnect the host cable and leave the devices in place. Iasis can retry entry into DFU or recovery and recover interrupted transfers within a restore. Once it asks the device to start installing, it won't start another installation automatically. If the job fails or the agent stops, check **Activity** and the device before trying again.

If **Restore…** is unavailable after an interruption, use the buttons on the [iPhone](https://support.apple.com/en-us/118106) or [iPad](https://support.apple.com/en-us/108925) to enter recovery mode, then choose **Restore…** in Iasis.

**Settings > Restore** sets the defaults for the app, [CLI](../crates/iasis/README.md#cli) and [hub button](../hardware/boards/iasis/README.md#controls). The button prefers local IPSWs. To power off restored Macs, enable **After Erasing a Mac > Shut Down**.

After a confirmed erase, the hub stops charging the Mac as it shuts down. Leave the cable unplugged for at least a second before connecting another device. Reconnecting power or restarting the hub can start the Mac.

## Port Power

A slashed bolt means the port is off. Select it and choose **Turn Power On** in **Details**. To switch one or more ports, use **Actions** or right-click the selection. You can switch empty ports too. Select a single faulted port to **Retry Power**. A port you turn off stays off until you turn it on or restart the hub.

**Cycle Power** briefly removes power from one connected device and starts the connection again. This can interrupt USB or wake a Mac. Wait for active jobs to finish.

Each hub shows how much of its power budget is reserved, including outstanding offers and estimated conversion losses. Choose **Power** at the top of the window to see the policy and power available on every port. **Details** adds the port's share of the reservation. Iasis doesn't measure consumption.

Each port keeps its policy until the hub restarts, including while switched off. **Limit** and **Priority** apply only on PD IN. On host power, the ports share the [host allowance](../hardware/boards/iasis/README.md#power). Eject mounted drives before connecting PD IN. Switching feeds can disconnect USB devices.

Select one or more ports in **Power** and change the policy in **Details**, or use the [CLI](../crates/iasis/README.md#port-power).

- **Automatic** shares power according to demand.
- **Limit** caps the power on offer.
- **Priority** favours the port up to a target when devices compete. Spare power can take it above the target.
- **Power Supply** outputs 4.2-20 V with a current limit of 0.05-4 A.

**Power Supply** drives the connector without CC or PD negotiation. The wrong voltage can damage equipment. Check the ports and voltage shown on the button. Applying the setting starts or changes the output on enabled ports. Off ports only save the setting. The light turns cyan while the supply runs.

For outputs up to 9 V, use a 9, 12, 15 or 20 V PD IN profile. Higher outputs require 15 or 20 V in. The hub must have enough free power for the requested voltage and current. If it refuses a live change, the previous setting remains in effect. Reduce another port's limit and wait for its reservation to fall, or use a larger supply.

If input power falls too far, the affected supply turns off and keeps its setting. Turn it back on when power returns. A sustained drop below 3.5 V after startup trips the port. Check the load before retrying.

**Details** compares measured voltage with the setpoint. A low reading can indicate current limiting. The hub doesn't measure current.

### Power Timeline

Select a port in **Power** and choose **Power Timeline** to record its voltage at about 100 samples per second. Markers show observed power, connection and setting changes. A brief change between observations can be missed. Point at the trace for individual readings. The live reading averages 250 ms, as does **Voltage** in **Details**.

**Stop** keeps the recording, and **Start** clears it for a new one. **Export CSV…** saves everything since **Start**, up to about an hour. Closing the window discards the recording.

## Images

Iasis downloads signed IPSWs from Apple as needed and verifies their SHA-256. To stage a batch in **Settings > Images**, choose **Add Image > Download…** or import an IPSW with **From File…**.

Connected models appear first. Search by name or model identifier, then use the download button beside each signed release you want. The picker stays open while downloads run one at a time. A checkmark means you have that exact file. Several models can share an image, and different images can have the same build number.

Open **Downloads** in the main window to see the queue. Hover over a queued or active download or focus it with the keyboard to cancel. A restore keeps any download it needs. You can retry a failed transfer in place.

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

Click the info button beside a hub's name for its details. Set its name and LED brightness there. Both are stored on the hub. **Power** shows what the hub gets from its power supply, or how much current the ports share on host power. **About** shows the serial number, hardware version and installed IasisOS version. The hardware version is unknown if the agent cannot read the hub.

Hover over **Update Available** beside a hub's name to compare IasisOS versions. Clicking it starts installation immediately. You can also update from the hub's details.

An update cuts power and USB to every port, including downstream hubs. It turns off manual supplies and restarts all ports enabled on **Automatic**. Finish transfers and jobs first. Iasis refuses updates that would interrupt known device work on the hub or a connected Iasis below it.
