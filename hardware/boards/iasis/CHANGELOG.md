# Changelog

## [1.1.0](https://github.com/hydazz/iasis/compare/iasis-board-v1.0.0...iasis-board-v1.1.0) (2026-12-19)


### Features

* charge devices without PD at up to 3 A ([f0fed78](https://github.com/hydazz/iasis/commit/f0fed78dd58c39dfe1f3b0557ea90e5d9b7da5f4))
* **firmware:** offer 4 A at 20 V through 5 A cables ([c71927d](https://github.com/hydazz/iasis/commit/c71927dcae859e6d5aec2f5606c09132a6366f59))
* **firmware:** sleep the screen and close untouched choices when idle ([fb06424](https://github.com/hydazz/iasis/commit/fb064243ec0803fa70ddc0ee77ac58ce209bfd95))
* **firmware:** switch idle ports to charging power in place ([28944e2](https://github.com/hydazz/iasis/commit/28944e2181fc0349a70b3d22ab8859be13be6b0d))
* **hardware:** black mainboard with a gold wordmark ([e74c6da](https://github.com/hydazz/iasis/commit/e74c6dab3e5110fbe4d4133314be5103694687ed))
* **hardware:** mount the mainboard on corner posts ([1dbedae](https://github.com/hydazz/iasis/commit/1dbedae80819af00ce6f4bb4fa40bdeb989f80d2))
* **hardware:** print each board's version on its silkscreen ([d7d6e61](https://github.com/hydazz/iasis/commit/d7d6e6184483906aef027a391994aebb5f6e6d5d))
* **hardware:** replace the Hub population with NoCM5 ([b7ffb27](https://github.com/hydazz/iasis/commit/b7ffb27360878208440344bcd9fc0243c9a92ead))
* **hardware:** SWD and ground test pads in place of the SWD header ([bfc0ba4](https://github.com/hydazz/iasis/commit/bfc0ba42a1ebed723337d74c3e60000b0c21c0df))
* **iasis:** unify port status and rebuild the CLI ([c32151a](https://github.com/hydazz/iasis/commit/c32151a200e573626cc2f4321e69ede4e8673b13))
* identify devices before confirming erase by ECID ([c61e806](https://github.com/hydazz/iasis/commit/c61e8062ff3c32f37dcf0eb81825e12925a423c3))
* **status:** retain restore and setup results per attachment ([f13ab38](https://github.com/hydazz/iasis/commit/f13ab389e911c1868a0d5d9f5e082931041adbf7))


### Bug Fixes

* **apps:** clarify the hub light guide ([b5f5ab3](https://github.com/hydazz/iasis/commit/b5f5ab334dc75b5db14a006342b628172f53234d))
* **app:** warn about restore power only while the host limiter is active ([61fe6e6](https://github.com/hydazz/iasis/commit/61fe6e67cf3f44d5562ece16d5f15448ead75298))
* **firmware:** point to the app when preparation fails ([78bf147](https://github.com/hydazz/iasis/commit/78bf14746100a0a6f7b56c35991a11512bdfa77e))
* **firmware:** show live restores and port faults on the hub ([de55fce](https://github.com/hydazz/iasis/commit/de55fce6579dda6eb9020d4dbf1bb264c9f21def))
* **hardware:** move the side LEDs inside the board edge ([58b4d7f](https://github.com/hydazz/iasis/commit/58b4d7ff92b55cc4b05e68269f7e9a44fdcc7306))
* **hardware:** tidy the mainboard silkscreen references ([4713979](https://github.com/hydazz/iasis/commit/47139794d31f4ee1eb48d68f6e99dda7fcc5dcda))
* **power:** standardise power terminology ([832997c](https://github.com/hydazz/iasis/commit/832997c285b48241487e8f5f48e815240498f72b))
* **restore:** check host power before starting a batch ([96baca9](https://github.com/hydazz/iasis/commit/96baca925578b6e0855cb4bc3a7c725910676aae))
* wait for power when host power runs short ([c01b465](https://github.com/hydazz/iasis/commit/c01b465307303ab0babb240bd343f494b731aa1f))
