# Renders

Open the assembled hub in Blender with `mise run //hardware/renders:open`. The task builds the geometry from the board and case CAD. In the Hub scene, hide **Screen lid** in the Outliner to see the mounted board. The Mainboard and Carrier scenes show each board on its own.

The cameras, lighting, materials and output paths live in `renders.blend`. **Case part** shows the empty enclosure for the parts list. **Hub** and **Share** show the assembled product.

Run `mise run //hardware/renders:render` for the still images. Run `mise run //site:model` to refresh the web meshes and textures, export the Product and Hardware collections, and optimise the GLBs for the site. After the first model build, use the view layers in **Web models** to inspect each collection.
