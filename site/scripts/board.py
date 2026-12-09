"""Bake the populated mainboard for the browser models."""

import math

import bpy
from geometry import ASSETS, BUILD, material, part

BOARD = BUILD / "boards/iasis"


def board_layers():
    """Keep the PCB from the evaluated Mainboard scene, including its soldered-pad attribute."""
    blend = BUILD.parent / "hardware/renders/renders.blend"
    with bpy.data.libraries.load(str(blend), link=True) as (_, library):
        library.objects = ["mainboard"]
    source = library.objects[0]
    layers = source.copy()
    layers.scale = (1, 1, 1)
    bpy.context.collection.objects.link(layers)

    tree = bpy.data.node_groups.new("Board surface", "GeometryNodeTree")
    for direction in ("INPUT", "OUTPUT"):
        tree.interface.new_socket(
            name="Geometry", in_out=direction, socket_type="NodeSocketGeometry"
        )
    board = bpy.data.materials["Board", source.library.filepath]
    pick = tree.nodes.new("GeometryNodeMaterialSelection")
    pick.inputs["Material"].default_value = board
    separate = tree.nodes.new("GeometryNodeSeparateGeometry")
    separate.domain = "FACE"
    tree.links.new(
        tree.nodes.new("NodeGroupInput").outputs["Geometry"], separate.inputs["Geometry"]
    )
    tree.links.new(pick.outputs["Selection"], separate.inputs["Selection"])
    surface = tree.nodes.new("GeometryNodeSetMaterial")
    ink = board.copy()
    surface.inputs["Material"].default_value = ink
    tree.links.new(separate.outputs["Selection"], surface.inputs["Geometry"])
    tree.links.new(
        surface.outputs["Geometry"], tree.nodes.new("NodeGroupOutput").inputs["Geometry"]
    )
    layers.modifiers.new("Board surface", "NODES").node_group = tree
    bpy.context.view_layer.update()
    return layers, ink


def board_artwork():
    """Project the studio shader's base colour, roughness and metallic channels onto the PCB."""
    layers, ink = board_layers()
    width, height, _ = layers.dimensions
    tree = ink.node_tree
    shader = tree.nodes.get("Principled BSDF")
    base = shader.inputs["Base Color"].links[0].from_socket
    # glTF stores roughness in green and metallic in blue.
    packed = tree.nodes.new("ShaderNodeCombineColor")
    tree.links.new(shader.inputs["Roughness"].links[0].from_socket, packed.inputs["Green"])
    tree.links.new(shader.inputs["Metallic"].links[0].from_socket, packed.inputs["Blue"])
    flat = tree.nodes.new("ShaderNodeEmission")
    tree.links.new(flat.outputs[0], tree.nodes.get("Material Output").inputs["Surface"])

    scene = bpy.context.scene
    scene.render.engine = "CYCLES"
    scene.cycles.samples = 8
    scene.cycles.use_denoising = False
    scene.render.resolution_x = round(width * 14)
    scene.render.resolution_y = round(height * 14)
    scene.render.resolution_percentage = 100
    scene.render.dither_intensity = 0
    scene.render.image_settings.quality = 94
    scene.render.image_settings.compression = 100
    scene.render.image_settings.color_mode = "RGB"
    bpy.ops.object.camera_add()
    camera = bpy.context.object
    camera.data.type = "ORTHO"
    camera.data.ortho_scale = width
    camera.data.clip_end = 200
    scene.camera = camera

    finishes = []
    for name, side in (("top", 1), ("bottom", -1)):
        camera.location.z = side * 50
        camera.rotation_euler.y = 0 if side == 1 else math.pi
        finish = material(f"Mainboard {name}", 1)
        output = finish.node_tree.nodes.get("Principled BSDF")
        output.inputs["Specular IOR Level"].default_value = shader.inputs[
            "Specular IOR Level"
        ].default_value
        for channel, data in (("colour", base), ("finish", packed.outputs["Color"])):
            colour = channel == "colour"
            scene.view_settings.view_transform = "Standard" if colour else "Raw"
            scene.render.image_settings.file_format = "JPEG" if colour else "PNG"
            path = ASSETS / f"mainboard-{name}-{channel}.{'jpg' if colour else 'png'}"
            scene.render.filepath = str(path)
            tree.links.new(data, flat.inputs["Color"])
            bpy.ops.render.render(write_still=True)
            texture = finish.node_tree.nodes.new("ShaderNodeTexImage")
            texture.image = bpy.data.images.load(str(path))
            if colour:
                finish.node_tree.links.new(texture.outputs["Color"], output.inputs["Base Color"])
            else:
                texture.image.colorspace_settings.name = "Non-Color"
                split = finish.node_tree.nodes.new("ShaderNodeSeparateColor")
                finish.node_tree.links.new(texture.outputs["Color"], split.inputs["Color"])
                finish.node_tree.links.new(split.outputs["Green"], output.inputs["Roughness"])
                finish.node_tree.links.new(split.outputs["Blue"], output.inputs["Metallic"])
        finishes.append(finish)
    bpy.data.objects.remove(camera, do_unlink=True)
    bpy.data.objects.remove(layers, do_unlink=True)
    return finishes, width, height


def mainboard():
    finishes, width, height = board_artwork()
    board = part("mainboard", material("Fibreglass edge", (0.21, 0.19, 0.085)))
    for finish in finishes:
        board.data.materials.append(finish)
    uv = board.data.uv_layers.new()
    for face in board.data.polygons:
        if abs(face.normal.z) < 0.99:
            continue
        top = face.normal.z > 0
        face.material_index = 1 if top else 2
        for index in face.loop_indices:
            v = board.data.vertices[board.data.loops[index].vertex_index].co
            uv.uv[index].vector = (0.5 + (v.x if top else -v.x) / width, 0.5 + v.y / height)
    return board


def fitted_components():
    bpy.ops.wm.ply_import(filepath=str(BOARD / "parts.ply"))
    obj = bpy.context.object
    colors = obj.data.color_attributes.active_color
    palette = {}
    for face in obj.data.polygons:
        rgb = tuple(colors.data[face.vertices[0]].color[:3])
        if rgb not in palette:
            palette[rgb] = len(obj.data.materials)
            obj.data.materials.append(material("Component finish", rgb))
        face.material_index = palette[rgb]
    obj.data.color_attributes.remove(colors)
    # Keep the CAD corner normals at the boundary between leads and packages.
    obj.scale = (0.001,) * 3
    return obj
