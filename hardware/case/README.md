# Iasis Case

Each case has 2 lid options. Use the windowed lid for the Adafruit 938 screen. Both lids fit the same tray and button.

| Case                      | Printed Dimensions      | STL Prefix |
| ------------------------- | ----------------------- | ---------- |
| Mainboard                 | 136.0 × 105.6 × 17.6 mm | None       |
| Mainboard and CM5 Carrier | 212.6 × 105.6 × 20.1 mm | `cm5-`     |

![Mainboard case with its plain lid, button and row of target sockets](preview/case.png)

![Wider CM5 case with its plain lid and row of target sockets](preview/case-cm5.png)

## Print

After [setting up the hardware tools](../tools/README.md#setup), export the parts from the repository root.

```sh
mise run //hardware/case:build
```

Print the tray, button and your chosen lid from `build/case/iasis/print/`. Choose `cover-passive.stl` for the plain lid or `cover-display.stl` for the screen. For either size with a screen, print `display-pins.stl` once for all 4 pins.

Use PLA, a 0.4 mm nozzle and 0.20 mm layers. Print the tray in white so the lights show through. Use a smooth plate for the tray so the adhesive feet stick. For contrasting lettering and a button ring, import the matching `-lettering.stl` and lid as parts of one object. Printing the lid alone leaves recessed markings.

## Assemble

Both sizes take 4 M3 × 12 mm pan-head screws, 4 M3 hex nuts and 4 small self-adhesive feet. Longer screws can reach the lid face.

1. Place the lid face down. Drop the button into its guide and slide the nuts into the inward-facing slots in the 4 outer posts.
2. If fitting the screen, point the flex cable edge toward the target ports. Rest the mounting ears on the posts. Press a printed pin through each corner until its head seats against the board, keeping pressure off the glass. Connect either STEMMA QT socket to the mainboard's display connector with a Qwiic cable.
3. Place the board component-side down on the lid posts. For the long case, fit the carrier and battery as described below before closing.
4. Lower the tray so its pegs pass through the board into the lid sockets. Fasten it from underneath and stick the feet near the corners, clear of the screws.

Open the case lid-down to keep the button and nuts in place. The firmware recovery buttons, BOOTSEL and RESET, sit under the lid.

### CM5 Assembly

The long lid fits the Waveshare CM4-HEATSINK (SKU 19623), a 55 × 40 × 5 mm cooler mounted 3 mm above the module PCB. Disconnect power before fitting or removing the carrier.

1. Fit the cooler screws from below and check the thermal pad touches the module with the spacers fitted.
2. Stick the SC1163 battery in the tray recess. Route its lead along the channel and pass the plug between the boards before joining them.
3. Align the rear edges and mate the side connector. Lay the wires side by side in the gap and seat the boards on the pegs.
4. Plug the battery into J104. Enable charging in the [CM5 configuration](../boards/cm5/README.md#rtc-battery).

To remove the battery, unplug J104 and separate the boards before passing the plug back through the gap.

## CAD

Run `mise run //hardware/case:test` for fit and motion checks. The `preview` task renders the cases with a graphics driver. Use `view` or `view-cm5` to inspect the matching assembly in OCP CAD Viewer. Switch lids under **Cover**. [Icon credits](src/iasis_case/icons/NOTICE).
