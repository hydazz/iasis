# Using Iasis

**Devices** shows what's connected. **Power** controls what each port supplies. Both views keep the same ports selected when devices disconnect or restart.

For multiple ports, **Actions** shows the target count for each command. Device commands skip empty ports and manual supplies. **Enter DFU** and **Advance Setup** also skip devices already in the requested state. All remaining targets must support the command.

## Install

| Host                                 | Install                                                                  |
| ------------------------------------ | ------------------------------------------------------------------------ |
| Apple silicon Mac, macOS 26 or later | [Mac app and command-line tools](macos/README.md#install)                |
| Debian 13 or Ubuntu 26.04            | [Linux app, command-line tools and service](linux/README.md#install)     |
| Windows                              | [Windows app, command-line tools and service](windows/README.md#install) |

On Linux, **Settings** is called **Preferences**.

## Hub Details and Port Labels

The hub's **Details** show its power budget, [presets](#presets) and firmware updates. The hub remembers its name, LED brightness and port labels. Labels stay with the port when you swap devices.

**Update IasisOS…** disconnects all ports, including downstream hubs. Device jobs on this hub or downstream Iasis hubs block updates. All ports restart enabled with the boot preset or, by default, **Automatic**.

## Port Power

A bolt means power is on. A circled bolt marks a manual supply and a slashed bolt means power is off. A clock means the port is enabled and waiting for power. A triangle marks a fault. Check **Details** before using **Retry Power**.

**Cycle Power** interrupts port power, which can disconnect USB devices or wake a Mac. **Restart** asks a supported Apple device to reboot. Switching off a bus-powered hub disconnects everything behind it.

A self-powered device can stay on USB with port power off. **Residual VBUS** means the hub is waiting for the connector voltage to fall below 0.8 V before switching power on.

### Reading the Budget

Rev A shows reserved power against the hub's budget. Reservations include outstanding offers and estimated conversion losses. Even at full reservation, the hub can make room for another device by lowering offers or renegotiating contracts.

In **Power**, Rev A shows the PD contract, USB-C advertisement or manual setting for each port. **Details** shows measured voltage. Hubs with current monitors show measured power in the rows and total port usage against the budget.

**USB Link** is the current connection. In **Cable Details**, **USB Rating** is the signalling rate per lane reported by the cable marker. **Rated Current** is the cable's capacity.

### Power Policies

Set a policy for one or more ports in **Power**. Each port keeps its policy through disconnects and power cycles until the hub restarts.

- **Automatic** shares power according to demand.
- **Limit** caps the power on offer.
- **Priority** favours the port up to a target when devices compete. Spare power can take it above that target.
- **Power Supply** sets a fixed voltage and current limit.

**Limit** and **Priority** apply on external power. On host power the ports share the [host allowance](../hardware/boards/iasis/README.md#power). Eject mounted drives before connecting PD IN. Switching supplies can disconnect USB devices.

### Power Supply

**Power Supply** drives the connector without checking what the device accepts. An incorrect voltage can damage equipment. The app and [CLI](../crates/iasis/README.md#port-power) share the confirmation preference.

The range is 4.2-20 V and 0.05-4 A. You can enter voltages in 0.02 V steps.

For outputs up to 9 V, use a 9, 12, 15 or 20 V PD IN profile. Higher outputs require 15 or 20 V in. Other devices may charge more slowly to make room. If the hub can't cover the change, the previous setting stays in effect.

**Apply** changes the setting even when the port is off. Turning the port off releases its reservation. Turning it on or cycling power resumes the applied setting. If a running supply loses input power, it stays off until you turn it on again.

Cyan indicates a running supply. A voltage below the setpoint can indicate current limiting. Rev A doesn't measure current. A sustained drop below 3.5 V after startup trips the port. Check the load before retrying.

### Presets

A hub stores up to 4 presets. Each captures the policies of all 5 ports, excluding their on/off state. You can preview, rename or remove presets in hub **Details**.

- **Overwrite** replaces a preset with the current policies.
- **Apply** changes all 5 policies together. If the hub can't supply them, none change. A checkmark means the current policies match.
- **Boot Preset** sets the policies for every hub restart, even without a host. A manual supply waits for sufficient input power before starting. Choosing or overwriting a boot preset with a manual supply has its own confirmation.

### Power Timeline

The hub samples port voltage at about 100 Hz. **Power Timeline** also plots current on hubs with current monitors. **Events** shows individual timestamps for grouped annotations.

The hub timestamps output changes alongside voltage samples. USB and setting changes use the time the agent first saw them. The live voltage averages up to 250 ms of samples. In **Details** it refreshes at about 1 Hz and immediately on output changes or faults.

**Stop** keeps the recording. **Start** clears it. **Export CSV…** saves up to an hour of samples from the last start. Closing the window discards the recording.

## Restore or Revive

**Restore…** erases the device. **Revive** attempts to repair its software while preserving user data. Both run in the agent and continue if you close the app.

- For an Apple silicon Mac, connect its [DFU port](https://support.apple.com/en-us/120694). For an Intel Mac with a T2 chip, use [Apple's firmware recovery procedure](https://support.apple.com/en-us/108900).
- On Windows, open [Apple Devices](windows/README.md#apple-devices) before working with iPhones or iPads.
- Iasis checks [host power limits](../hardware/boards/iasis/README.md#power) per hub. If a batch needs more power, connect external power or try fewer devices. **Power limit reached** can remain for 30 seconds while the supply stabilises.

### Preparing a Batch

Iasis prepares the whole selection together. If prompted, unlock the device and tap **Trust**, or put it into recovery on the same port. Recovery and DFU don't require trust.

**Cancel** stops preparation for the entire batch. Pairing remains in effect and devices already in recovery or DFU stay there.

Once all devices are ready, **Revive** starts immediately. **Restore** asks for confirmation before erasing. If a downloaded image differs from the latest signed release, Iasis offers a choice first. For mixed batches, **Prefer Local** uses downloaded images where possible. **Prefer Latest** uses the latest signed release available for each device.

After confirmation, Iasis follows each device by ECID, even if it moves ports. Each restore starts independently with the confirmed build and setup options. A missing device doesn't hold up the others.

### Activity and Recovery

**Activity** shows progress, time estimates and recent results in start order. Results survive disconnection and agent restarts. **Show in Activity** opens the record for a device. Its result also stays on the port until the device leaves or another job starts.

**Cancel Job** withdraws a single job while it waits for an image. Once installation starts, you can no longer cancel it.

If the hub disconnects, reconnect the host cable and leave the devices in place. Iasis can retry entry into DFU or recovery and resume interrupted transfers within an installation. It won't start another installation automatically. Check **Activity** and the device before retrying.

If Iasis can't open a session, check for an unlock or trust prompt and reconnect the device. If **Restore…** remains unavailable, put the [iPhone](https://support.apple.com/en-us/118106) or [iPad](https://support.apple.com/en-us/108925) into recovery and try again.

### Restore Settings

**Settings > Restore** sets the defaults for the app, [CLI](../crates/iasis/README.md#cli) and [hub button](../hardware/boards/iasis/README.md#controls). The button prefers local IPSWs.

With **After Erasing a Mac > Shut Down** enabled, the hub stops charging the Mac as it shuts down after a confirmed erase. Leave the cable unplugged for at least 1 second before connecting another device. Reconnecting power or restarting the hub can start the Mac.

## Restore Images

Iasis downloads IPSWs from Apple as needed, verifies their SHA-256 and [caches them on the host](../crates/iasis/README.md#files). Use **Restore Images** to download or import IPSWs in advance.

Several models can share an IPSW, and different files can have the same build number. A checkmark identifies the exact file on hand. **Get Info** lists compatible models. You can't cancel a download or remove an image while a restore needs it.

If the catalog is offline, Iasis tries the newest matching local IPSW. Apple's signing service must still be reachable. Iasis keeps shared images when one model loses signing support.

## iPhone & iPad Setup

**Advance Setup** applies the language and region in **Settings > Restore**, activates the device and optionally requests enrollment. Run it on selected devices or enable **Advance Setup After Erase**. Some Setup Assistant screens may remain.

Activation uses the host's internet connection. **Request Enrollment** requires an Automated Device Enrollment profile and internet access on the device over Wi-Fi or [USB internet sharing](#usb-internet-sharing).

After installation, **Restarting** can last several minutes while Setup Assistant starts. With automatic setup off, Iasis checks startup only over an existing trusted connection. If prompted, unlock the device and tap **Trust**. Other devices can continue.

If Iasis can't confirm startup, look for Hello on the device. You can run **Advance Setup** once it appears. If you see **iPad Partially Set Up**, choose **Continue with Partial Set-Up** to keep the current setup.

**Restore** and **Advance Setup** have separate results. If setup fails after a successful restore, retry setup alone or finish on the device.

## Supervision

A supervised iPhone or iPad can trust this host automatically when its enrollment profile includes the host's supervision certificate.

1. In **Settings > Restore > Supervision**, create or import an identity and export its certificate (`.cer`).
2. Add the certificate to the Automated Device Enrollment profile as a supervising host certificate. In Intune, under **Sync with computers**, choose **Allow Apple Configurator by certificate**.
3. Enroll the devices with that profile. Already enrolled devices need to be erased and enrolled again to use the new certificate.

To back up the identity or use it on another host, export the certificate and private key as a password-protected `.p12` file. Importing it replaces the receiving host's identity. Linux and Windows require administrator approval for private key export and import. Anyone with the file and password can pair with devices that trust that certificate.

## USB Internet Sharing

Enable **Share Internet over USB** in **Settings > General** on [macOS](macos/README.md#permissions) or [Linux](linux/README.md#usb-internet-sharing). macOS requires helper approval. Linux support depends on the USB driver.

The network icon means the host is ready to share. **Internet Sharing** in port **Details** shows whether a device is using it. Sharing resumes after a device restarts and keeps the host awake while active.

## Save a Diagnostic Report

**Save Diagnostic Report…** includes versions, connected devices and recent events. Reports can contain ECIDs and serial numbers. See [diagnostic fields](../crates/iasis/README.md#save-a-diagnostic-report).
