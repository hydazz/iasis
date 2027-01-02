# Changelog

## [1.1.0](https://github.com/hydazz/iasis/compare/iasis-board-v1.0.0...iasis-board-v1.1.0) (2027-01-02)


### Features

* charge devices without PD at up to 3 A ([f176f0e](https://github.com/hydazz/iasis/commit/f176f0ef5ff13379ab2cec3312edd4c4ee1feec5))
* **cli:** fold diagnostics into -v and split jobs show and follow ([b0062e5](https://github.com/hydazz/iasis/commit/b0062e5cb9645a17c4a4511ff96aef9eaa0af0c4))
* **controls:** separate port cycles from restarts and keep job results visible ([c9102ed](https://github.com/hydazz/iasis/commit/c9102ed7a41cecf183a52386b3badc2b7667930c))
* **firmware:** offer 4 A at 20 V through 5 A cables ([7343a02](https://github.com/hydazz/iasis/commit/7343a02a891fdf39d0f53a1f379826f837d64fe4))
* **firmware:** sleep the screen and close untouched choices when idle ([59f0083](https://github.com/hydazz/iasis/commit/59f0083888501f12f1b46998c6cf6126f49642a7))
* **firmware:** switch idle ports to charging power in place ([d4410c9](https://github.com/hydazz/iasis/commit/d4410c939593c00cef37529331bd5e0fe77b7640))
* **hardware:** black mainboard with a gold wordmark ([4dc1e92](https://github.com/hydazz/iasis/commit/4dc1e928e3175b2e627e0787fe5aaa63106f0431))
* **iasis:** unify port status and rebuild the CLI ([f34f74c](https://github.com/hydazz/iasis/commit/f34f74cd897ab231cbddff7a496c6ff6271d393f))
* identify devices before confirming erase by ECID ([cf408e0](https://github.com/hydazz/iasis/commit/cf408e04a55bfdae205e72826fd7175b3be4fa0a))
* **panel:** show connected ports, action targets and job results ([a27baf2](https://github.com/hydazz/iasis/commit/a27baf201d6cc70c492c79d89512790acaf3ca9f))
* **power:** allocate shared power by demand, limits and priority ([755eb56](https://github.com/hydazz/iasis/commit/755eb56f0bb26ae9b70bf1a2478cf8fe2a567403))
* **power:** check available power before switching on a supply ([4541e4c](https://github.com/hydazz/iasis/commit/4541e4cc1cdc645d1c61c7573dd591cb55d60507))
* **power:** drive a port as a programmable supply ([12f9a22](https://github.com/hydazz/iasis/commit/12f9a2254469b8e9dcc3d268bf283488a253d64a))
* **status:** retain restore and setup results per attachment ([e4b4861](https://github.com/hydazz/iasis/commit/e4b4861f08aa988541523ea95578de19138866f2))


### Bug Fixes

* **apps:** clarify the hub light guide ([097934d](https://github.com/hydazz/iasis/commit/097934decaf5d295c28115bd338ec9ed1badd631))
* **app:** warn about restore power only while the host limiter is active ([fc3f463](https://github.com/hydazz/iasis/commit/fc3f463814048c49ca7d7a7d303b498fab504286))
* **firmware:** open a shorted charging port within milliseconds and hold it off ([e0fdff0](https://github.com/hydazz/iasis/commit/e0fdff0f195ade4dee12f215804241a26ffc47fd))
* **firmware:** point to the app when preparation fails ([1776b66](https://github.com/hydazz/iasis/commit/1776b66bf718668703f33f792467978a71e7ade7))
* **firmware:** show live restores and port faults on the hub ([91acfcd](https://github.com/hydazz/iasis/commit/91acfcd3012ea92311455f65ea867839154f4222))
* **firmware:** wake the screen for host connections, not host sessions ([37d052c](https://github.com/hydazz/iasis/commit/37d052c0925c7a1be6271cf8fb50cd3a4bfe028a))
* **hardware:** fit the MOSFET lands to the fitted packages ([3cae363](https://github.com/hydazz/iasis/commit/3cae363804d908ee231106bc33160a773dabaf4e))
* **hardware:** tidy the mainboard silkscreen references ([9b823c8](https://github.com/hydazz/iasis/commit/9b823c88a42658839ae1d3ed6e8ccd23e93dadcb))
* **power:** show the budget used by active charging agreements ([d2fdbe1](https://github.com/hydazz/iasis/commit/d2fdbe152851e21a0af5cdfbdef1347aeb81b67d))
* **power:** standardise power terminology ([508a765](https://github.com/hydazz/iasis/commit/508a7659bf823ac0e79cfebb2f21625fa1d83861))
* **restore:** check host power before starting a batch ([db4ec0b](https://github.com/hydazz/iasis/commit/db4ec0b4f5225d8dbcae1cb2eddad8f373ddb7b1))
* **restore:** retry interrupted handoffs and wait for the device to restart ([4322495](https://github.com/hydazz/iasis/commit/4322495a506352b30476bbed387d1ac8fd4ae2ad))
* wait for power when host power runs short ([45f54b1](https://github.com/hydazz/iasis/commit/45f54b101549a92135ae912cb1d7bc9b4cdd6f2c))
