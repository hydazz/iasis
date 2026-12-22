# Changelog

## [1.1.0](https://github.com/hydazz/iasis/compare/iasis-board-v1.0.0...iasis-board-v1.1.0) (2026-12-22)


### Features

* charge devices without PD at up to 3 A ([3e1e82f](https://github.com/hydazz/iasis/commit/3e1e82fe01e96a6710a6020bd42e75bdfe6d7e26))
* **cli:** fold diagnostics into -v and split jobs show and follow ([6d7d626](https://github.com/hydazz/iasis/commit/6d7d626f4375110bfd2c336672331488f68310c0))
* **firmware:** offer 4 A at 20 V through 5 A cables ([7ee3038](https://github.com/hydazz/iasis/commit/7ee3038b6d6211b69b5688adc24c0ef5397a9308))
* **firmware:** sleep the screen and close untouched choices when idle ([85d70ec](https://github.com/hydazz/iasis/commit/85d70eccb04f06e82382f411f87492e0fcdd19d9))
* **firmware:** switch idle ports to charging power in place ([70b0e72](https://github.com/hydazz/iasis/commit/70b0e7234356aea017dce1e8abefdb9272195d4c))
* **hardware:** black mainboard with a gold wordmark ([a5947ac](https://github.com/hydazz/iasis/commit/a5947ac038d6d920063cc19224596833a627f56b))
* **hardware:** replace the Hub population with NoCM5 ([a04476c](https://github.com/hydazz/iasis/commit/a04476cbbddfbb7af4c68de3bacf4d5216b26872))
* **iasis:** unify port status and rebuild the CLI ([091d334](https://github.com/hydazz/iasis/commit/091d334ea9189d332720b495cfb7600e6fae333b))
* identify devices before confirming erase by ECID ([c164f8e](https://github.com/hydazz/iasis/commit/c164f8e9e39082b916c8e10bf565e3b85634b65c))
* **status:** retain restore and setup results per attachment ([f4a8c9e](https://github.com/hydazz/iasis/commit/f4a8c9eca3dd0f8354ce2807928898aa6708aced))


### Bug Fixes

* **apps:** clarify the hub light guide ([ee601bc](https://github.com/hydazz/iasis/commit/ee601bc907bf290ae7189bd188b3833d5cdb23d2))
* **app:** warn about restore power only while the host limiter is active ([2110b53](https://github.com/hydazz/iasis/commit/2110b5319c7a94af03adf6b32ca47dc69b423490))
* **firmware:** point to the app when preparation fails ([7d4365c](https://github.com/hydazz/iasis/commit/7d4365cb171e47318ea1632ae81172b7a5755ab0))
* **firmware:** show live restores and port faults on the hub ([3234d43](https://github.com/hydazz/iasis/commit/3234d436db0bf2948f6a145f4a3344a50d7b0626))
* **firmware:** wake the screen for host connections, not host sessions ([b2486fc](https://github.com/hydazz/iasis/commit/b2486fc69e4a511c5f86dd96651376cfa2ecb889))
* **hardware:** move the side LEDs inside the board edge ([745d217](https://github.com/hydazz/iasis/commit/745d2170f3e80f09cc70aaa0d53b09eb8d903914))
* **hardware:** tidy the mainboard silkscreen references ([7f5e1bc](https://github.com/hydazz/iasis/commit/7f5e1bc775a4720f166dd5ad5b1f04929bfb732a))
* **power:** show the budget used by active charging agreements ([2aecf02](https://github.com/hydazz/iasis/commit/2aecf023bc6498494e7eb7fddfad122eec6ab441))
* **power:** standardise power terminology ([1c0c0ad](https://github.com/hydazz/iasis/commit/1c0c0ada36aa9c97af198bb5c74558bc2642774a))
* **restore:** check host power before starting a batch ([a33eeef](https://github.com/hydazz/iasis/commit/a33eeefe448de1687ab910052ae2de95c2156953))
* wait for power when host power runs short ([3a5acf2](https://github.com/hydazz/iasis/commit/3a5acf2c96038f8bc1b88e46784fa785cd152549))
