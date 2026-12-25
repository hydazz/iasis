# CM5 Carrier

The carrier adds a Raspberry Pi Compute Module 5 host inside the [CM5 case](../../case/README.md#cm5-assembly). Its side connector carries USB and power from the Iasis board. The carrier has Ethernet, an M.2 socket, an accessory USB-C port and a USB-C service port.

> [!WARNING]
> The carrier is unbuilt and unsupported. IasisOS leaves its power off at cold start. The requirements below describe the design.

<img src="../../renders/carrier.webp" alt="CM5 carrier" width="520">

## Requirements

| Part         | Requirement                                                                            |
| ------------ | -------------------------------------------------------------------------------------- |
| Iasis Board  | Default assembly with the side connector and power feed                                |
| Power Supply | USB-C PD with a 20 V profile, connected to the Iasis board. The carrier reserves 35 W. |
| Storage      | Module eMMC or an NVMe SSD. CM5 Lite needs an SSD.                                     |
| NVMe SSD     | M-key 2230, 2242 or 2280, up to 6 W                                                    |
| Fan          | Up to 0.4 A, rated for at least 5.19 V                                                 |
| RTC Battery  | Raspberry Pi SC1163 rechargeable ML2020                                                |

Disconnect power before mating or separating the boards. The service port connects to the CM5 for provisioning and recovery. Hold the RPIBOOT button while applying main-board power to enter USB boot mode. For the accessory port's 5 V / 1.5 A allowance, set `PSU_MAX_CURRENT=5000` in the [CM5 EEPROM configuration](https://www.raspberrypi.com/documentation/computers/raspberry-pi.html#PSU_MAX_CURRENT).

### RTC Battery

Plug the SC1163 into J104. To charge it, add the following line to `/boot/firmware/config.txt` and reboot. Enable charging only with the specified rechargeable battery. [Raspberry Pi RTC setup](https://www.raspberrypi.com/documentation/computers/raspberry-pi.html#enable-battery-charging).

```ini
dtparam=rtc_bbat_vchg=3000000
```

## Fabrication

Follow the [board tools setup](../../tools/README.md#setup) and run these commands from the repository root.

```sh
mise run //hardware/boards/cm5:lint
mise run //hardware/boards/cm5:fab
```

`build/boards/cm5/` contains `gerbers.zip`, `bom.csv` and `cpl.csv`.

The carrier measures 75.1 × 102 mm. The other checkout settings match the [Iasis board](../iasis/README.md#jlcpcb-order-economic).
