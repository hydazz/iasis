# Iasis

Iasis is an open-source, programmable USB-C hub. Its 5 ports share a 10 Gbps upstream link and negotiate USB Power Delivery independently. Manage power from the [desktop apps](apps/README.md), [CLI](crates/iasis/README.md) or [local API](crates/api/README.md).

For Apple deployment, Iasis can put devices into DFU mode and restore up to 5 at a time.

<img src="hardware/renders/hub.webp" alt="Iasis hub" width="560">

## What's Inside

| Part                                         | What It's For                                                         |
| -------------------------------------------- | --------------------------------------------------------------------- |
| [Hub](hardware/boards/iasis/README.md)       | Using the hub, connecting power and getting a board made              |
| [CM5 Carrier](hardware/boards/cm5/README.md) | An optional onboard host with Ethernet and NVMe                       |
| [Case](hardware/case/README.md)              | Printed enclosures for either board combination, with a choice of lid |
| [Apps](apps/README.md)                       | Managing ports and preparing Apple devices                            |
| [Host Tools](crates/iasis/README.md)         | The `iasis` command line and `iasisd` background service              |
| [IasisOS](crates/firmware/README.md)         | Building, flashing and recovering the hub firmware                    |
| [Agent API](crates/api/README.md)            | Writing a client for the host service                                 |
| [USB Protocol](crates/protocol/README.md)    | Communicating directly with the hub                                   |
| [Board Tools](hardware/tools/README.md)      | Checking boards and exporting fabrication files                       |

## Restore Times

Approximate times with the image already downloaded.

| Device | Image        | Transfer |  1 Mac | 5 Macs |
| ------ | ------------ | -------- | -----: | -----: |
| M1 Air | macOS 27.0   | USB 2    | 14 min | 53 min |
| M5 Air | macOS 27.2.1 | USB 3    |  4 min |  7 min |

## Credits

- [RestoreKit](https://github.com/fcjr/restorekit) - Restore engine and DFU dongle schematics
- [Asahi Linux](https://asahilinux.org/docs/hw/soc/usb-pd/) - Apple USB PD command reference
- [libimobiledevice](https://libimobiledevice.org/) - Device recovery and IPSW installation
- [IPSW Downloads](https://ipsw.me/) - Signed firmware catalog
- [Embassy](https://embassy.dev/) - USB stack and RP2354 drivers
- [Raspberry Pi](https://pip-assets.raspberrypi.com/categories/1214-rp2350/documents/RP-010329-CA-1-RP2350B%20Minimal%20KiCAD.zip) - RP2350B reference layout

## Licence

Iasis is licensed under [Apache-2.0](LICENSE). Third-party files carry their own licences and notices.
