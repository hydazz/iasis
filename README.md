# Iasis

Iasis is an open-source 5-port USB-C hub with 10 Gbps connectivity, USB Power Delivery and per-port power control. It can put Apple devices into DFU mode, revive them or restore them.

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

## Credits

- [RestoreKit](https://github.com/fcjr/restorekit) - Restore engine and DFU dongle schematics
- [Asahi Linux](https://asahilinux.org/docs/hw/soc/usb-pd/) - Apple USB PD command reference
- [libimobiledevice](https://libimobiledevice.org/) - Device recovery and IPSW installation
- [IPSW Downloads](https://ipsw.me/) - Signed firmware catalog
- [Embassy](https://embassy.dev/) - USB stack and RP2354 drivers
- [Raspberry Pi](https://pip-assets.raspberrypi.com/categories/1214-rp2350/documents/RP-010329-CA-1-RP2350B%20Minimal%20KiCAD.zip) - RP2350B reference layout

## Licence

Iasis is licensed under [Apache-2.0](LICENSE). Third-party files carry their own licences and notices.
