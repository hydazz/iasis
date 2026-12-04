# Iasis Case

Print the short case for the [mainboard](../boards/iasis/README.md) or the long case for the mainboard and [CM5 carrier](../boards/cm5/README.md). Both sizes have a plain lid and a lid with a screen window.

| Case                      | Shell Dimensions        | STL Prefix |
| ------------------------- | ----------------------- | ---------- |
| Mainboard                 | 136.0 × 105.6 × 18.0 mm | None       |
| Mainboard and CM5 Carrier | 212.6 × 105.6 × 20.5 mm | `cm5-`     |

<img src="../renders/case.webp" alt="Mainboard case" width="440">

## Components

| Part              |       Qty | Specification                                                                  |
| ----------------- | --------: | ------------------------------------------------------------------------------ |
| Button-head screw |         4 | M3 × 8 mm, ISO 7380-1                                                          |
| Hex spacer        |         4 | [Würth 970080321][spacer]. M3 through-threaded, 8 mm long, 5.5 mm across flats |
| Push-in foot      |         4 | [Heyco G2007][feet]                                                            |
| Epoxy             | As needed | Bonds the spacers to the lid                                                   |

For the windowed lid, add:

| Part              |      Qty | Specification                                    |
| ----------------- | -------: | ------------------------------------------------ |
| Screen            |        1 | [Adafruit 938][screen], 1.3-inch, 128 × 64       |
| Screen cable      |        1 | [Adafruit 4210][cable], 100 mm STEMMA QT / Qwiic |
| Double-sided tape | 2 strips | 1.5 × 17 mm each, 0.4 mm thick                   |

[spacer]: https://www.digikey.com/en/products/detail/w%C3%BCrth-elektronik/970080321/6174752
[feet]: https://www.digikey.com.au/en/products/detail/heyco-products-corporation/G2007/15906710
[screen]: https://au.mouser.com/en/ProductDetail/Adafruit/938?qs=sGAEpiMZZMuFsBaAIg2w5dcb%2FtPbjOMknrB5waJFvJvpheJHwgsBbw%3D%3D
[cable]: https://au.mouser.com/en/ProductDetail/485-4210

## Print

[Set up the hardware tools](../tools/README.md#setup), then export the parts from the repository root:

```sh
mise run //hardware/case:build
```

Choose `fdm/` or `resin/` under `build/case/iasis/`. For the long case, use the files with the `cm5-` prefix. The STLs are oriented for printing.

| Print  | Qty | File                                         |
| ------ | --: | -------------------------------------------- |
| Base   |   1 | `base.stl`                                   |
| Button |   1 | `button.stl`                                 |
| Lid    |   1 | `lid.stl` (plain) or `lid-oled.stl` (screen) |

Use a light-coloured lid so the port lights show through the front wall. For FDM, use a 0.4 mm nozzle and 0.20 mm layers. For a second colour, load the lid and its matching `-markings.stl` as parts of one object. Without the inlay, the markings are recessed by 0.2 mm. Resin lids have 0.8 mm recessed markings.

## Assemble

1. Epoxy a spacer into each hex socket in the lid. Seat all 4 fully and let the epoxy cure.
2. If fitting the screen, place a strip of tape on each side of the glass face, outside the active area. With the lid face down, lower the screen glass-first onto the 4 pads. Point the flex cable toward the row of USB-C ports and align the 2 corner holes with the lid pins.
3. For the short case, seat the mainboard on the base pegs. For the long case, follow [CM5 Assembly](#cm5-assembly).
4. Place the button on the switch, skirt down. If fitting the screen, connect either STEMMA QT socket to the mainboard's display connector.
5. Lower the lid straight over the board. Hold the case together, turn it over and screw the base to the spacers. Push the feet into the base.

Open the case lid-down to keep the button in place. BOOTSEL and RESET are under the lid.

### CM5 Assembly

| Part        |         Qty | Specification                                                                                                                               |
| ----------- | ----------: | ------------------------------------------------------------------------------------------------------------------------------------------- |
| Heatsink    |           1 | [Waveshare CM4-HEATSINK](https://www.waveshare.com/product/cm4-heatsink.htm), SKU 19623. 55 × 40 × 5 mm, mounted 3 mm above the module PCB. |
| RTC battery | 1 if fitted | [Raspberry Pi SC1163](https://www.raspberrypi.com/products/rtc-battery/), rechargeable ML2020                                               |

Disconnect power before fitting or removing the carrier.

1. Fit the heatsink screws from below. With its spacers fitted, check the thermal pad touches the module.
2. If fitting the RTC battery, stick it in the base recess. Route the lead along the channel and pass the plug between the boards before joining them.
3. Align the rear edges, mate the side connector and seat both boards on the pegs. Keep the battery wires side by side in the gap.
4. If using the battery, plug it into J104 and [enable RTC charging](../boards/cm5/README.md#rtc-battery).

To remove the battery, unplug J104 and separate the boards before passing the plug back through the gap.

## CAD

Run `mise run //hardware/case:test` to check fit, cable access and button travel for both sizes and print processes. Use the case's `view` or `view-cm5` task to inspect the assembly in OCP CAD Viewer. Switch lids under **Lid**. [Icon credits](src/iasis_case/icons/NOTICE).
