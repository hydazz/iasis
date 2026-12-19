# Iasis Case

The standard case fits the [Iasis board](../boards/iasis/README.md). The CM5 case also fits the [carrier](../boards/cm5/README.md). Both take a plain or OLED lid.

| Case          | Shell Dimensions        | STL Prefix |
| ------------- | ----------------------- | ---------- |
| Standard Case | 136.8 × 105.6 × 18.0 mm | None       |
| CM5 Case      | 213.4 × 105.6 × 20.5 mm | `cm5-`     |

<img src="../renders/case.webp" alt="Standard case" width="440">

## Components

| Part              | Standard Case | CM5 Case | Specification               |
| ----------------- | ------------: | -------: | --------------------------- |
| Button-head screw |             4 |        7 | M3 × 10 mm, ISO 7380-1      |
| Brass insert      |             4 |        7 | M3, 4 mm OD × 5 mm, knurled |
| Push-in foot      |             4 |        4 | [Heyco G2007][feet]         |

### OLED Lid

| Part         | Qty | Specification                                    |
| ------------ | --: | ------------------------------------------------ |
| Screen       |   1 | [Adafruit 938][screen], 1.3-inch, 128 × 64       |
| Screen cable |   1 | [Adafruit 4210][cable], 100 mm STEMMA QT / Qwiic |

[feet]: https://www.digikey.com.au/en/products/detail/heyco-products-corporation/G2007/15906710
[screen]: https://au.mouser.com/en/ProductDetail/Adafruit/938?qs=sGAEpiMZZMuFsBaAIg2w5dcb%2FtPbjOMknrB5waJFvJvpheJHwgsBbw%3D%3D
[cable]: https://au.mouser.com/en/ProductDetail/485-4210

## Print

[Set up the hardware tools](../tools/README.md#setup), then export the parts from the repository root:

```sh
mise run //hardware/case:build
```

STLs are in `build/case/iasis/`. Use the `cm5-` files for the CM5 case. Both sizes use the same OLED pins.

| Print       | Qty | File                                       |
| ----------- | --: | ------------------------------------------ |
| Base        |   1 | `base.stl`                                 |
| Button      |   1 | `button.stl`                               |
| LED bracket |   1 | `led-bracket.stl`                          |
| Lid         |   1 | `lid.stl` (plain) or `lid-oled.stl` (OLED) |
| OLED pin    |   2 | `display-pin.stl` (OLED only)              |

These settings work well with PLA.

| Setting                           | Value   |
| --------------------------------- | ------- |
| Outer wall speed                  | 60 mm/s |
| Slow down outer walls for cooling | Off     |
| Layer time for cooling slowdown   | 30 s    |
| Auxiliary fan                     | Off     |
| Seam position                     | Back    |

A light-coloured lid lets the port lights show through. Print the LED bracket in black to reduce light bleed. For a dual-colour lid, import the lid and matching `-markings.stl` as one object and assign the inlays a second colour.

## Assemble

1. Heat-set the brass inserts flush with the post faces.
2. For an OLED lid, seat the screen glass-down over the two locating pegs, flex toward the USB-C ports. Press the two printed pins through the remaining holes until their heads sit against the screen PCB.
3. Seat the Iasis board on the standard case standoffs. For the CM5 case, follow [CM5 Assembly](#cm5-assembly).
4. Place the bracket over the six LEDs with the openings facing the front and the tabs pointing back.
5. Fit the button skirt-down on the switch. If fitted, connect either OLED STEMMA QT socket to the Iasis board's display connector.
6. Fit the lid and hold it against the base while turning the case over. Fasten through the base and board into the inserts, then fit the feet.

Open the case lid-down to keep the button in place. BOOTSEL, RESET and the CM5 carrier's RPIBOOT button are under the lid.

### CM5 Assembly

| Part        |         Qty | Specification                                                                                                                               |
| ----------- | ----------: | ------------------------------------------------------------------------------------------------------------------------------------------- |
| Heatsink    |           1 | [Waveshare CM4-HEATSINK](https://www.waveshare.com/product/cm4-heatsink.htm), SKU 19623. 55 × 40 × 5 mm, mounted 3 mm above the module PCB. |
| RTC battery | 1 if fitted | [Raspberry Pi SC1163](https://www.raspberrypi.com/products/rtc-battery/), rechargeable ML2020                                               |

Disconnect power before fitting or removing the carrier.

1. Fit the heatsink screws from below with the spacers in place. Check thermal pad contact.
2. For RTC backup, stick the battery in the base recess. Route the lead in the channel and pass the plug between the boards before mating them.
3. Align the rear edges, mate the side connector and seat both boards on the standoffs. Keep the battery wires side by side in the gap.
4. If using the battery, plug it into J104 and [enable RTC charging](../boards/cm5/README.md#rtc-battery).

To remove the battery, unplug J104 and separate the boards before passing the plug back through the gap.

## CAD

Run `mise run //hardware/case:test` to check fit, cable access and button travel for both sizes.

See the credits for the [Adafruit OLED model](src/iasis_case/models/NOTICE) and [icons](src/iasis_case/icons/NOTICE).
