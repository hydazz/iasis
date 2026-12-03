# Using Iasis

Iasis can restore devices individually or in batches across several hubs. On a Mac, open Iasis from the menu bar. On Linux and Windows, use the `iasis` command. Both talk to the host agent, `iasisd`, which looks after the hubs and runs the jobs.

## Install

| Host                                 | Install                                                            |
| ------------------------------------ | ------------------------------------------------------------------ |
| Apple silicon Mac, macOS 26 or later | [Mac app and command-line tools](macos/README.md#install)          |
| Debian or Ubuntu                     | [Linux package and service](../crates/iasis/README.md#linux)       |
| Windows                              | [Windows installer and service](../crates/iasis/README.md#windows) |

## Restore or Revive

**Restore erases all data on the selected devices and reinstalls their system software.** To keep the data, choose **Revive**. On a Mac, Revive repairs the firmware and recoveryOS. On an iPhone or iPad, it reinstalls the operating system.

1. Connect the devices to the hub with data cables. For a Mac, use its [DFU port](https://support.apple.com/en-us/120694). If the hub can't put an iPhone or iPad in DFU, Iasis asks it to restart into recovery. Unlock it and tap **Trust** if prompted.
2. In Iasis, select the devices by hub and port number. Command-click to select several. Hover over a port's status for help if an action is unavailable for the selection.
3. Choose **Restore…** in the toolbar, or **Revive** in the **Device** menu. If the devices share the host's power and Iasis warns about the load, connect a power supply to the hub or choose **Continue**.
4. Iasis identifies the selected devices before asking to erase them. This can restart a device into DFU or recovery. Confirm the identified device or device count. If offered, choose the latest signed releases or prefer compatible local images. Each identified device present when you confirm can restore, including one that moved to another port.

Select a single device to see its installation stage, progress, estimated time left and any error in the inspector. Open **Window > Activity** to see recent jobs, including results for devices that have disconnected. Restore results show installation and the reported erase checkpoint separately. The status bar shows the time until the last device finishes when all have estimates. Each job runs independently, so a device waiting for Trust or failing during installation doesn't stop the others.

An erased Mac restarts into Setup Assistant. To leave it powered off, select **Settings > Restore > After Erasing a Mac > Shut Down**. A revived Mac restarts and may ask for an administrator's password in recoveryOS.

To put a device into DFU without erasing it, choose **Device > Enter DFU**. **Device > Restart** sends a restart request. To start a restore at the hub, use the [button controls](../hardware/boards/iasis/README.md#controls). For terminal commands, see the [CLI guide](../crates/iasis/README.md#cli).

## Images

An IPSW is a restore image. One Mac image can serve every Mac that release supports. iPhone and iPad images cover smaller groups of models. In **Settings > Images**, use **Get Info** to see which devices an image supports.

Iasis downloads a signed release for the device when it needs one. To get an image before a batch, choose **Add Image > Download…**, pick a model and select a release. To import an IPSW, choose **Add Image > From File…**. Downloads come from Apple and Iasis checks their SHA-256. If the release catalog is offline, Iasis tries the newest local image for that device. Installation still needs Apple's signing service.

Allow about 26 GB for a Mac image or 11 GB for an iPad image, plus space to extract an image for each concurrent restore. Iasis keeps IPSWs in the [agent's cache](../crates/iasis/README.md#files). A restore drops an unlisted build once the catalog offers the same OS version or newer. The system can also clear the cache. To free space, choose **Remove Image** once the restores using it finish.

## iPhone and iPad Setup

In **Settings > Restore**, choose a language and region. Enable **Request Enrollment** for devices with an Automated Device Enrollment profile.

Select the iPhones and iPads, then choose **Device > Advance Setup**. Iasis applies the language and region where Setup Assistant still needs them, activates the devices and requests enrollment if enabled. To run those steps after an erase started from the app or hub button, enable **Advance Setup After Erase**.

The host needs internet access for activation. Each device needs Wi-Fi or [USB internet sharing](#usb-internet-sharing) to reach its enrollment service. **Continue on Device** in the inspector means someone needs to complete a step in Setup Assistant, such as signing in or answering a **Partially Set Up** prompt.

## Supervision

A supervised iPhone or iPad can trust this host automatically if its enrollment profile includes the host's supervision certificate. The agent creates an identity the first time it starts.

1. In **Settings > Restore > Supervision**, open the identity menu and choose **Export…**. Save the certificate (`.cer`).
2. Add it to the Automated Device Enrollment profile as a supervising host certificate. In Intune, under **Sync with computers**, choose **Allow Apple Configurator by certificate**.
3. Enroll the devices with that profile. For an already enrolled device, tap **Trust** if prompted, then erase and enroll it again to apply the new certificate.

To back up the identity or use it on another host, export the certificate **and private key** as a password-protected `.p12` file. Choose **Import…** on the receiving host to replace its identity. Anyone with the file and password can pair with devices that trust that certificate.

## USB Internet Sharing

On a Mac, turn on **Share Internet over USB** in **Settings > General** and [approve sharing on first use](macos/README.md#permissions). On [Linux](../crates/iasis/README.md#linux), run `iasis sharing on`. Sharing requires a device with a supported USB Ethernet interface. Windows hosts don't support sharing.

Devices use the host's internet connection over the same cable they use to charge and restore. While any port is sharing, Iasis prevents host idle sleep. The display can still sleep. Sharing resumes when a device restarts. If a device can't get online, check **Internet Sharing** in its inspector or run `iasis sharing` to see which ports the host is serving.

## Save a Diagnostic Report

On a Mac, choose **Help > Save Diagnostic Report…**. From the command line, run [`iasis report`](../crates/iasis/README.md#save-a-diagnostic-report).

## Hub Settings

Choose a hub in **Settings > Hubs** to name it or change the brightness of its lights. The hub remembers both settings when you move it to another host. To install the bundled IasisOS, wait for restores to finish and choose **Update to** beside the firmware version. The hub disconnects and its ports briefly lose power during the update.
