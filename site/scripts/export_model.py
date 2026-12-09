"""Export the assembled hub and its clear-case view for the website."""

import sys
from pathlib import Path

import bpy
import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent))
from geometry import ASSETS, BUILD, material, part

from board import fitted_components, mainboard

bpy.ops.wm.read_factory_settings(use_empty=True)


shell = material("Frosted white polymer", 0.54, roughness=0.46)
shell_shader = shell.node_tree.nodes.get("Principled BSDF")
shell_shader.inputs["Transmission Weight"].default_value = 0.12
shell_shader.inputs["IOR"].default_value = 1.46
hub = part("hub", shell)
# Only the top face of the board is visible through the vents.
bpy.ops.mesh.primitive_cube_add(size=1, location=(0, 0, 0.0008))
substrate = bpy.context.object
substrate.name = "Board substrate"
substrate.dimensions = (0.128, 0.097, 0.0016)
substrate.data.materials.append(material("Solder mask", (0.011, 0.053, 0.025)))

# Map whole faces so the front LEDs don't bleed onto the lid.
uv = hub.data.uv_layers.new()
for face in hub.data.polygons:
    front = face.normal.y < -0.5 and face.center.y < -51
    for index in face.loop_indices:
        v = hub.data.vertices[hub.data.loops[index].vertex_index].co
        uv.uv[index].vector = ((v.x + 68) / 136, (v.z + 6) / 20) if front else (0, 0)

w, h = 768, 112
xx, zz = np.meshgrid((np.arange(w) + 0.5) / w * 136 - 68, (np.arange(h) + 0.5) / h * 20 - 6)
pixels = np.zeros((h, w, 4), dtype=np.float32)
pixels[:, :, 3] = 1


def lights(name):
    vertices = (ASSETS / f"{name}.ply").read_text().split("end_header\n")[1]
    return [tuple(map(float, line.split())) for line in vertices.splitlines()]


# Front-panel order matches IasisOS.
positions = [*lights("port-lights"), *lights("status-light")]
hues = [
    (1, 0.04, 0.08),
    (1, 0.53, 0.025),
    (0.08, 1, 0.22),
    (0.025, 0.82, 1),
    (0.04, 0.17, 1),
    (0.77, 0.04, 1),
]
for (x, _, z), hue in zip(positions, hues, strict=True):
    d = (xx - x) ** 2 + (zz - z) ** 2
    glow = np.exp(-d / 2.5) + 0.39 * np.exp(-d / 14)
    pixels[:, :, :3] += glow[:, :, None] * np.array(hue)
image = bpy.data.images.new("Panel lights", width=w, height=h, alpha=False)
image.pixels.foreach_set(pixels.ravel())
image.pack()
light_map = shell.node_tree.nodes.new("ShaderNodeTexImage")
light_map.image = image
shell.node_tree.links.new(light_map.outputs["Color"], shell_shader.inputs["Emission Color"])
shell_shader.inputs["Emission Strength"].default_value = 1.6
button = part("button", material("Button", 0.46, 0.07))
glass = part("glass", material("Display bezel", 0.006, 0.12, 0.24))

# Apply the framebuffer to the glass. Mesh quantisation can merge two close surfaces.
picture = part("picture", glass.data.materials[0])
coords = [v.co for v in picture.data.vertices]
xmin, xmax = min(v.x for v in coords), max(v.x for v in coords)
ymin, ymax = min(v.y for v in coords), max(v.y for v in coords)
bpy.data.objects.remove(picture, do_unlink=True)

framebuffer = bpy.data.images.load(str(ASSETS / "screen.bmp"))
width, height = framebuffer.size
pixels = np.empty((height, width, 4), dtype=np.float32)
framebuffer.pixels.foreach_get(pixels.ravel())
# Oversample so close-ups retain square pixels under linear filtering.
padded = np.zeros((height + 2, width + 2, 4), dtype=np.float32)
padded[:, :, 3] = 1
padded[1:-1, 1:-1] = pixels
pixels = padded.repeat(4, axis=0).repeat(4, axis=1)
image = bpy.data.images.new(
    "OLED pixels", width=pixels.shape[1], height=pixels.shape[0], alpha=False
)
image.pixels.foreach_set(pixels.ravel())
image.pack()

screen = material("OLED", 1)
glass.data.materials.append(screen)
tex = screen.node_tree.nodes.new("ShaderNodeTexImage")
tex.extension = "EXTEND"
tex.image = image
screen.node_tree.links.new(
    tex.outputs["Color"], screen.node_tree.nodes.get("Material Output").inputs["Surface"]
)
uv = glass.data.uv_layers.new()
for face in glass.data.polygons:
    if face.normal.z < 0.99:
        continue
    face.material_index = 1
    for index in face.loop_indices:
        v = glass.data.vertices[glass.data.loops[index].vertex_index].co
        uv.data[index].uv = (
            (1 + (v.x - xmin) / (xmax - xmin) * width) / (width + 2),
            (1 + (v.y - ymin) / (ymax - ymin) * height) / (height + 2),
        )

bpy.ops.wm.ply_import(filepath=str(BUILD / "boards/iasis/shells.ply"))
ports = bpy.context.object
metal = material("Connector shells", 0.62, 0.85, 0.28)
plastic = material("Connector inserts", 0.012)
contact = material("Gold contacts", (0.83, 0.49, 0.11), 0.82, 0.27)
for mat in (metal, plastic, contact):
    ports.data.materials.append(mat)
colors = ports.data.color_attributes.active_color
for face in ports.data.polygons:
    r, g, b, _ = colors.data[face.vertices[0]].color_srgb
    face.material_index = 1 if r < 0.35 else 2 if r > b * 1.5 else 0
ports.data.color_attributes.remove(colors)
ports.scale = (0.001,) * 3


def export(name):
    bpy.ops.export_scene.gltf(
        filepath=str(ASSETS / f"{name}.glb"),
        export_format="GLB",
        use_active_scene=True,
        export_animations=False,
        export_cameras=False,
        export_lights=False,
    )


export("iasis-site")

# Bake the board in its own scene so the enclosure does not obscure its artwork.
bpy.context.window.scene = bpy.data.scenes.new("Parts")
board = [mainboard(), fitted_components(), ports]
display = [part("display-pcb", material("Display PCB", (0.015, 0.075, 0.19))), glass]


def export_parts(name, parts):
    scene = bpy.data.scenes.new(name)
    bpy.context.window.scene = scene
    for obj in parts:
        scene.collection.objects.link(obj)
    export(name)


shell_shader.inputs["Alpha"].default_value = 0.25
shell_shader.inputs["Transmission Weight"].default_value = 0
export_parts("hardware-site", [hub, button, *board, *display])
