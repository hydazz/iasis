"""Render the photo that link previews show: Iasis on a dark desk with its lights on."""

import math
import sys
from pathlib import Path

import bpy
import numpy as np
from mathutils import Matrix, Vector

sys.path.insert(0, str(Path(__file__).resolve().parent))
from geometry import material

# Blender resolves // from renders.blend.
OUT = "//../../site/src/assets/share"
SIZE = np.array((1200, 630))
MARGIN = np.array((150, 90))  # pixels
VIEW = (math.radians(-28), math.radians(24))  # azimuth from the front, elevation
# The site hero's rainbow, in firmware order with the status light last.
RAINBOW = [
    (1, 0.04, 0.08),
    (1, 0.53, 0.025),
    (0.08, 1, 0.22),
    (0.025, 0.82, 1),
    (0.04, 0.17, 1),
    (0.77, 0.04, 1),
]


def stage():
    scene = bpy.data.scenes["Hub"].copy()
    scene.name = "Share"
    for child in list(scene.collection.children):
        if child.name in {"Hub lights", "Hub camera"}:
            scene.collection.children.unlink(child)
    render = scene.render
    render.resolution_x, render.resolution_y = SIZE
    render.resolution_percentage = 100
    render.film_transparent = False
    render.image_settings.file_format = "JPEG"
    render.image_settings.quality = 90
    render.filepath = OUT
    # JPEG metadata would otherwise carry the local path of renders.blend.
    render.use_stamp_filename = False
    world = bpy.data.worlds.new("Dark room")
    world.use_nodes = True
    world.node_tree.nodes["Background"].inputs["Color"].default_value = (0.004, 0.004, 0.005, 1)
    scene.world = world
    bpy.context.window.scene = scene
    return scene


def points(scene):
    depsgraph = bpy.context.evaluated_depsgraph_get()
    found = []
    for obj in scene.objects:
        obj = obj.evaluated_get(depsgraph)
        if obj.type != "MESH" or not obj.data.vertices:
            continue
        co = np.empty(len(obj.data.vertices) * 3)
        obj.data.vertices.foreach_get("co", co)
        world = np.array(obj.matrix_world)
        found.append(co.reshape(-1, 3) @ world[:3, :3].T + world[:3, 3])
    return np.concatenate(found)


def rainbow(scene):
    """Give each LED its own colour. The file instances one shared light on every LED."""
    leds = bpy.data.collections["LEDs"]
    parents = {o.name for o in leds.all_objects}
    depsgraph = bpy.context.evaluated_depsgraph_get()
    placed = []
    for instance in depsgraph.object_instances:
        if not instance.is_instance or instance.object.type != "LIGHT":
            continue
        if instance.parent.original.name not in parents:
            continue
        status = instance.parent.original.name == "Status lights"
        placed.append((status, Matrix(instance.matrix_world), instance.object.original))
    scene.collection.children.unlink(leds)

    lights = bpy.data.collections.new("Rainbow")
    scene.collection.children.link(lights)
    # Port lights left to right, then the status light, each with its spill.
    order = sorted({(s, round(m.translation.x, 4)) for s, m, _ in placed})
    for status, matrix, light in placed:
        colour = RAINBOW[order.index((status, round(matrix.translation.x, 4)))]
        data = light.data.copy()
        data.color = colour
        obj = bpy.data.objects.new(light.name, data)
        obj.matrix_world = matrix
        lights.objects.link(obj)


def desk(scene, floor):
    plane = bpy.data.meshes.new("Desk")
    plane.from_pydata([(-3, -3, 0), (3, -3, 0), (3, 3, 0), (-3, 3, 0)], [], [(0, 1, 2, 3)])
    obj = bpy.data.objects.new("Desk", plane)
    obj.location.z = floor
    obj.data.materials.append(material("Dark desk", 0.012, roughness=0.32))
    scene.collection.objects.link(obj)


def area(scene, name, location, target, size, energy, colour=(1, 1, 1)):
    data = bpy.data.lights.new(name, "AREA")
    data.shape = "DISK"
    data.size = size
    data.energy = energy
    data.color = colour
    obj = bpy.data.objects.new(name, data)
    obj.location = location
    obj.rotation_euler = (Vector(target) - Vector(location)).to_track_quat("-Z", "Y").to_euler()
    scene.collection.objects.link(obj)


def camera(scene, cloud):
    centre = (cloud.min(0) + cloud.max(0)) / 2
    azimuth, elevation = VIEW
    back = np.array(
        (
            math.sin(azimuth) * math.cos(elevation),
            -math.cos(azimuth) * math.cos(elevation),
            math.sin(elevation),
        )
    )
    obj = bpy.data.objects.new("Share camera", bpy.data.cameras.new("Share camera"))
    obj.data.lens = 85
    obj.data.clip_start = 0.01
    obj.rotation_euler = Vector(-back).to_track_quat("-Z", "Y").to_euler()
    scene.collection.objects.link(obj)
    scene.camera = obj
    axes = np.array(obj.rotation_euler.to_matrix())
    pixels = SIZE[0] * obj.data.lens / obj.data.sensor_width
    distance = 1.0
    for _ in range(12):
        local = (cloud - centre - distance * back) @ axes
        image = local[:, :2] / -local[:, 2:] * pixels
        low, high = image.min(0), image.max(0)
        distance *= max((high - low) / (SIZE - 2 * MARGIN))
    obj.location = centre + distance * back
    obj.data.shift_x, obj.data.shift_y = (low + high) / 2 / SIZE[0]
    return centre


def main():
    scene = stage()
    cloud = points(scene)
    centre = camera(scene, cloud)
    floor = cloud[:, 2].min()
    desk(scene, floor)
    rainbow(scene)
    # A soft key behind and to the left rims the lid. A weak fill keeps the front readable.
    area(scene, "Key", centre + (-0.32, 0.38, 0.42), centre, 0.45, 9)
    area(scene, "Fill", centre + (0.45, -0.55, 0.12), centre, 0.6, 0.8, (0.86, 0.9, 1))
    area(scene, "Top", centre + (0, 0, 0.5), centre, 0.25, 0.6)
    bpy.ops.render.render(write_still=True, scene=scene.name)


if __name__ == "__main__":
    main()
