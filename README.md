# Iasis

Iasis is an open-source 5-port USB-C hub with 10 Gbps connectivity, USB Power Delivery (PD) and per-port power control. This was built to prepare batches of Apple devices for (re)deployment. The hub handles DFU entry and the host runs the revives and restores.

<img src="hardware/renders/hub.webp" alt="Iasis hub" width="560">

## What's Inside

| Part                                               | What It's For                                                         |
| -------------------------------------------------- | --------------------------------------------------------------------- |
| [Iasis Mainboard](hardware/boards/iasis/README.md) | Using the hub, connecting power and getting a board made              |
| [CM5 Carrier](hardware/boards/cm5/README.md)       | An optional onboard host with Ethernet and NVMe                       |
| [Case](hardware/case/README.md)                    | Printed enclosures for either board combination, with a choice of lid |
| [Apps](apps/README.md)                             | Restoring devices, managing images and advancing setup                |
| [Host Tools](crates/iasis/README.md)               | The `iasis` command line and `iasisd` background service              |
| [IasisOS](crates/firmware/README.md)               | Building, flashing and recovering the hub firmware                    |
| [Agent API](crates/api/README.md)                  | Writing a client for the host service                                 |
| [USB Protocol](crates/protocol/README.md)          | Communicating directly with the hub                                   |
| [Board Tools](hardware/tools/README.md)            | Checking boards and exporting fabrication files                       |

## Restore Times

Elapsed time with the image already downloaded. Macs restoring together share the upstream link (480 Mbps for USB 2, 10 Gbps for USB 3).

| Image        | Image Transfer | Measured On |     1 Mac |       5 Macs |
| ------------ | -------------- | ----------- | --------: | -----------: |
| macOS 27.0   | USB 2          | M1 Air      | 13–15 min |    48–58 min |
| macOS 27.2.1 | USB 3          | M5 Air      |   4–5 min | 7 min 29 sec |

## Credits

- [RestoreKit](https://github.com/fcjr/restorekit) - Restore engine and DFU dongle schematics
- [Asahi Linux](https://asahilinux.org/docs/hw/soc/usb-pd/) - Apple USB PD command reference
- [libimobiledevice](https://libimobiledevice.org/) - Device recovery and IPSW installation
- [IPSW Downloads](https://ipsw.me/) - Signed firmware catalog
- [Embassy](https://embassy.dev/) - USB stack and RP2354 drivers
- [Raspberry Pi](https://pip-assets.raspberrypi.com/categories/1214-rp2350/documents/RP-010329-CA-1-RP2350B%20Minimal%20KiCAD.zip) - RP2350B reference layout

## Licence

Iasis is licensed under [Apache-2.0](LICENSE). Third-party files carry their own licences and notices.
