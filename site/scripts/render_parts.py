"""Render the mainboard, resin case and screen for the waitlist."""

import math
import sys
from pathlib import Path

import bpy
import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent))
from geometry import BUILD, compact, material, part

# Blender resolves // from renders.blend.
OUT = "//../../site/src/assets/parts/"
SIZE = np.array((1200, 750))
MARGIN = 40  # pixels
TILT = math.radians(45)  # hub.webp's view, from the front

# The STLs use print-bed coordinates. These transforms put them back around the board.
RESIN = {
    "base": ((0, 0, -5.4), (0, 0, 0)),
    "lid-oled": ((0, 0, 12.6), (0, math.pi, 0)),
    "button": ((49, -9, 12.8), (math.pi, 0, 0)),
}


def stage(name, lights="Board lights", quality=90):
    scene = bpy.data.scenes["Mainboard"].copy()
    scene.name = name
    for child in list(scene.collection.children):
        scene.collection.children.unlink(child)
    scene.collection.children.link(bpy.data.collections[lights])
    scene.render.resolution_x, scene.render.resolution_y = SIZE
    scene.render.image_settings.quality = quality
    scene.render.filepath = OUT + name
    bpy.context.window.scene = scene
    return scene


def frame(scene):
    bpy.context.window.scene = scene
    depsgraph = bpy.context.evaluated_depsgraph_get()
    points = []
    for obj in scene.objects:
        obj = obj.evaluated_get(depsgraph)
        if obj.type != "MESH":
            continue
        co = np.empty(len(obj.data.vertices) * 3)
        obj.data.vertices.foreach_get("co", co)
        world = np.array(obj.matrix_world)
        points.append(co.reshape(-1, 3) @ world[:3, :3].T + world[:3, 3])
    points = np.concatenate(points)

    camera = bpy.data.objects.new(scene.name, bpy.data.cameras.new(scene.name))
    camera.data.lens = 135
    camera.data.clip_start = 0.01
    camera.rotation_euler = (TILT, 0, 0)
    scene.collection.objects.link(camera)
    scene.camera = camera
    axes = np.array(camera.rotation_euler.to_matrix())
    centre = (points.min(0) + points.max(0)) / 2
    pixels = SIZE[0] * camera.data.lens / camera.data.sensor_width
    distance = 1.0
    for _ in range(12):
        local = (points - centre - distance * axes[:, 2]) @ axes
        image = local[:, :2] / -local[:, 2:] * pixels
        low, high = image.min(0), image.max(0)
        distance *= max((high - low) / (SIZE - 2 * MARGIN))
    camera.location = centre + distance * axes[:, 2]
    camera.data.shift_x, camera.data.shift_y = (low + high) / 2 / SIZE[0]


def oled():
    """Map the firmware image onto the screen glass."""
    picture = part("picture", bpy.data.materials["Picture"])
    coords = [v.co for v in picture.data.vertices]
    xmin, xmax = min(v.x for v in coords), max(v.x for v in coords)
    ymin, ymax = min(v.y for v in coords), max(v.y for v in coords)
    bpy.data.objects.remove(picture, do_unlink=True)

    glass = part("glass", bpy.data.materials["Screen glass"])
    screen = bpy.data.materials["Picture"].copy()
    pixels = screen.node_tree.nodes["Image Texture"]
    screen.node_tree.links.remove(pixels.inputs["Vector"].links[0])
    glass.data.materials.append(screen)
    uv = glass.data.uv_layers.new()
    for face in glass.data.polygons:
        if face.normal.z < 0.99:
            continue
        face.material_index = 1
        for index in face.loop_indices:
            v = glass.data.vertices[glass.data.loops[index].vertex_index].co
            uv.data[index].uv = ((v.x - xmin) / (xmax - xmin), (v.y - ymin) / (ymax - ymin))
    board = part("display-pcb", material("Display PCB", (0.015, 0.075, 0.19), roughness=0.3))
    return [board, glass]


def resin(name, finish):
    bpy.ops.wm.stl_import(filepath=str(BUILD / f"case/iasis/resin/{name}.stl"))
    obj = bpy.context.object
    obj.data.materials.append(finish)
    compact(obj)
    bpy.ops.object.shade_smooth_by_angle(angle=math.radians(30))
    (x, y, z), turn = RESIN[name]
    obj.location = (x / 1000, y / 1000, z / 1000)
    obj.rotation_euler = turn
    return obj


def case(name, finish, module):
    # The board lighting leaves the front of the case in shadow.
    scene = stage(name, "Hub lights", quality=96)
    for part_name in RESIN:
        resin(part_name, finish)
    for obj in module:
        scene.collection.objects.link(obj.copy())
    return scene


def scenes():
    board = stage("board")
    board.collection.objects.link(bpy.data.objects["mainboard"])
    display = stage("display")
    module = oled()

    white = material("Matte white resin", (0.8, 0.78, 0.73), roughness=0.85)
    staged = [board, display, case("case", white, module)]
    for scene in staged:
        frame(scene)
    return staged


if __name__ == "__main__":
    for scene in scenes():
        bpy.ops.render.render(write_still=True, scene=scene.name)
