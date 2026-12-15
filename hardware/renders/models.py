"""Refresh the web collections' CAD meshes and textures, then run their saved exporters."""

import math
import sys
from pathlib import Path

import bmesh  # pyright: ignore[reportMissingImports]
import bpy  # pyright: ignore[reportMissingImports]
import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent))
from board import bake_board

BUILD = Path(__file__).resolve().parents[2] / "build"
ASSETS = BUILD / "renders"
LIBRARY = ASSETS / "web-meshes.blend"


def stl(name, slots=1):
    bpy.ops.wm.stl_import(filepath=str(ASSETS / f"{name}.stl"))
    mesh = bpy.context.object.data
    edit = bmesh.new()
    edit.from_mesh(mesh)
    bmesh.ops.remove_doubles(edit, verts=list(edit.verts), dist=0.0005)
    bmesh.ops.dissolve_limit(
        edit, angle_limit=math.radians(1.5), verts=list(edit.verts), edges=list(edit.edges)
    )
    edit.to_mesh(mesh)
    edit.free()
    for _ in range(slots):
        mesh.materials.append(None)
    return mesh


def ply(name, slots):
    bpy.ops.wm.ply_import(filepath=str(BUILD / "boards/iasis" / f"{name}.ply"))
    mesh = bpy.context.object.data
    for _ in range(slots):
        mesh.materials.append(None)
    return mesh


def enclosure():
    mesh = stl("hub")
    uv = mesh.uv_layers.new()
    for face in mesh.polygons:
        # Classify whole faces so the light map doesn't bleed onto the lid.
        front = face.normal.y < -0.5 and face.center.y < -51
        for index in face.loop_indices:
            v = mesh.vertices[mesh.loops[index].vertex_index].co
            uv.uv[index].vector = ((v.x + 68) / 136, (v.z + 6) / 20) if front else (0, 0)
    return mesh


def glass(width, height):
    # The glass carries the framebuffer. Quantisation can merge a second, coplanar surface.
    stl("picture", slots=0)
    xmin, ymin, _ = bpy.context.object.bound_box[0]
    xmax, ymax, _ = bpy.context.object.bound_box[6]
    mesh = stl("glass", slots=2)
    uv = mesh.uv_layers.new()
    for face in mesh.polygons:
        if face.normal.z < 0.99:
            continue
        face.material_index = 1
        for index in face.loop_indices:
            v = mesh.vertices[mesh.loops[index].vertex_index].co
            uv.uv[index].vector = (
                (1 + (v.x - xmin) / (xmax - xmin) * width) / (width + 2),
                (1 + (v.y - ymin) / (ymax - ymin) * height) / (height + 2),
            )
    return mesh


def connectors():
    mesh = ply("shells", slots=3)
    colors = mesh.color_attributes.active_color
    for face in mesh.polygons:
        r, _, b, _ = colors.data[face.vertices[0]].color_srgb
        face.material_index = 1 if r < 0.35 else 2 if r > b * 1.5 else 0
    mesh.color_attributes.remove(colors)
    return mesh


def mainboard():
    mesh = stl("mainboard", slots=3)
    lower, upper = bpy.context.object.bound_box[0], bpy.context.object.bound_box[6]
    width, height = upper[0] - lower[0], upper[1] - lower[1]
    uv = mesh.uv_layers.new()
    for face in mesh.polygons:
        if abs(face.normal.z) < 0.99:
            continue
        top = face.normal.z > 0
        face.material_index = 1 if top else 2
        for index in face.loop_indices:
            v = mesh.vertices[mesh.loops[index].vertex_index].co
            uv.uv[index].vector = (0.5 + (v.x if top else -v.x) / width, 0.5 + v.y / height)

    # Only a patch of the PCB is visible through the opaque cover's vents.
    bpy.ops.mesh.primitive_cube_add(size=2)
    substrate = bpy.context.object.data
    for vertex in substrate.vertices:
        vertex.co = [upper[i] if vertex.co[i] > 0 else lower[i] for i in range(3)]
    substrate.materials.append(None)
    return mesh, substrate


def write_image(name, pixels):
    height, width, _ = pixels.shape
    image = bpy.data.images.new(name, width=width, height=height, alpha=False)
    image.pixels.foreach_set(pixels.ravel())
    image.filepath_raw = str(ASSETS / name)
    image.save()
    bpy.data.images.remove(image)


def framebuffer():
    frame = bpy.data.images.load(str(ASSETS / "screen.bmp"))
    width, height = frame.size
    pixels = np.empty((height, width, 4), dtype=np.float32)
    frame.pixels.foreach_get(pixels.ravel())
    bpy.data.images.remove(frame)
    # Clamp to a black bezel, including rows or columns whose edge pixels are lit.
    padded = np.zeros((height + 2, width + 2, 4), dtype=np.float32)
    padded[..., 3] = 1
    padded[1:-1, 1:-1] = pixels
    write_image("oled.png", padded)
    return width, height


def panel_lights():
    width, height = 384, 56
    x, z = np.meshgrid(
        (np.arange(width) + 0.5) / width * 136 - 68, (np.arange(height) + 0.5) / height * 20 - 6
    )
    pixels = np.zeros((height, width, 4), dtype=np.float32)
    pixels[..., 3] = 1
    # Colours seen through the lid, with radii in millimetres.
    for name, colour in (("port-lights", (0, 1, 0)), ("status-light", (0, 0.95, 0.76))):
        rows = (ASSETS / f"{name}.ply").read_text().split("end_header\n")[1]
        for row in rows.splitlines():
            led_x, _, led_z = map(float, row.split())
            r2 = (x - led_x) ** 2 + (z - led_z) ** 2
            glow = 0.33 * np.exp(-r2 / 1.6**2) + 0.67 * np.exp(-r2 / 4.6**2)
            core = 0.46 * np.exp(-r2 / 1.05**2)
            tint = (glow - core)[..., None] * colour + core[..., None]
            pixels[..., :3] += 0.9 * tint
    write_image("panel-lights.png", pixels)


def refresh_meshes():
    width, height = framebuffer()
    panel_lights()
    previous = bpy.context.scene
    stage = bpy.data.scenes.new("CAD import")
    bpy.context.window.scene = stage
    board, substrate = mainboard()
    meshes = {
        "Web enclosure": enclosure(),
        "Web lettering": stl("hub-lettering"),
        "Web button": stl("button"),
        "Web LED bracket": stl("led-bracket"),
        "Web glass": glass(width, height),
        "Web connectors": connectors(),
        "Web mainboard": board,
        "Web substrate": substrate,
        "Web components": ply("parts", slots=1),
        "Web display PCB": stl("display-pcb"),
        "Web display components": stl("display-components"),
        "Web display flex": stl("display-flex"),
    }
    for name, mesh in meshes.items():
        mesh.name = name
    tmp = LIBRARY.with_suffix(".tmp.blend")
    bpy.data.libraries.write(str(tmp), set(meshes.values()), compress=True)
    tmp.replace(LIBRARY)
    bpy.context.window.scene = previous
    for obj in list(stage.objects):
        mesh = obj.data
        bpy.data.objects.remove(obj, do_unlink=True)
        bpy.data.meshes.remove(mesh)
    bpy.data.scenes.remove(stage)


def main():
    refresh_meshes()
    bake_board(ASSETS)
    bpy.data.libraries[LIBRARY.name].reload()
    for image in bpy.data.images:
        if image.source == "FILE" and Path(bpy.path.abspath(image.filepath)).parent == ASSETS:
            image.reload()
    bpy.context.window.scene = bpy.data.scenes["Web models"]
    bpy.context.window.view_layer = bpy.context.scene.view_layers["Export"]
    if bpy.ops.wm.collection_export_all() != {"FINISHED"}:
        raise RuntimeError("Collection export failed")


if __name__ == "__main__":
    main()
