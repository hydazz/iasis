# Mainboard Versions

The board version is printed on the PCB. Iasis samples the five target voltages and the charging rail directly. It reserves power from USB and PD contracts.

| Feature                     | 1.0.0                                                                        |
| --------------------------- | ---------------------------------------------------------------------------- |
| Current telemetry           | Negotiated current                                                           |
| Temperature diagnostics     | Two thermistors on the RP2354 ADC, plus the RP2354 die                       |
| Host-fed port current limit | 0.51 A nominal. A port can trip below 500 mA.                                |
| Debug connections           | SWD header and 3.3 V UART TX on GPIO0. UART header pins 1–3 are NC, GND, TX. |

Board 1.0.0 exceeds the USB 2 suspend-current limit on host power.
