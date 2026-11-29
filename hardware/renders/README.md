# Renders

`renders.blend` contains the hub, case, mainboard and CM5 carrier scenes.

[Set up the board tools](../tools/README.md#setup). mise installs Blender the first time you run these tasks. From the repository root, export the geometry and screen, then render the WebP images into this directory.

```sh
mise run //hardware/renders:assets
mise run //hardware/renders:render
```

To choose a GPU, append `--cycles-device METAL` or `--cycles-device OPTIX` to the render command.
