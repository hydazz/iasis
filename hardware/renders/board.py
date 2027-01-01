"""Bake the studio PCB's solder mask, copper and silkscreen for glTF."""

import math

import bpy  # pyright: ignore[reportMissingImports]


def board_surface(scene):
    source = bpy.data.objects["board"].copy()
    source.scale = (1, 1, 1)
    scene.collection.objects.link(source)

    # Keep the evaluated board's soldered-pad attribute, but remove the fitted components.
    tree = bpy.data.node_groups.new("Board surface", "GeometryNodeTree")
    for direction in ("INPUT", "OUTPUT"):
        tree.interface.new_socket(
            name="Geometry", in_out=direction, socket_type="NodeSocketGeometry"
        )
    board = bpy.data.materials["Board"]
    pick = tree.nodes.new("GeometryNodeMaterialSelection")
    pick.inputs["Material"].default_value = board
    separate = tree.nodes.new("GeometryNodeSeparateGeometry")
    separate.domain = "FACE"
    tree.links.new(
        tree.nodes.new("NodeGroupInput").outputs["Geometry"], separate.inputs["Geometry"]
    )
    tree.links.new(pick.outputs["Selection"], separate.inputs["Selection"])
    ink = board.copy()
    surface = tree.nodes.new("GeometryNodeSetMaterial")
    surface.inputs["Material"].default_value = ink
    tree.links.new(separate.outputs["Selection"], surface.inputs["Geometry"])
    tree.links.new(
        surface.outputs["Geometry"], tree.nodes.new("NodeGroupOutput").inputs["Geometry"]
    )
    source.modifiers.new("Board surface", "NODES").node_group = tree
    bpy.context.view_layer.update()
    return source, ink


def strip_text(path):
    """Drop the render times and paths Blender embeds, so identical bakes give identical files."""
    data = path.read_bytes()
    png = path.suffix == ".png"
    at = 8 if png else 2
    kept = [data[:at]]
    while at < len(data):
        if png:
            size = int.from_bytes(data[at : at + 4]) + 12
            text = data[at + 4 : at + 8] == b"tEXt"
        elif data[at + 1] == 0xDA:
            # The rest of a JPEG is image data.
            size, text = len(data) - at, False
        else:
            size = int.from_bytes(data[at + 2 : at + 4]) + 2
            text = data[at + 1] == 0xFE
        if not text:
            kept.append(data[at : at + size])
        at += size
    path.write_bytes(b"".join(kept))


def bake_board(out):
    previous = bpy.context.scene
    scene = bpy.data.scenes.new("Board artwork")
    bpy.context.window.scene = scene
    layers, ink = board_surface(scene)
    width, height, _ = layers.dimensions
    tree = ink.node_tree
    shader = tree.nodes["Principled BSDF"]
    base = shader.inputs["Base Color"].links[0].from_socket
    # glTF stores roughness in green and metallic in blue.
    packed = tree.nodes.new("ShaderNodeCombineColor")
    tree.links.new(shader.inputs["Roughness"].links[0].from_socket, packed.inputs["Green"])
    tree.links.new(shader.inputs["Metallic"].links[0].from_socket, packed.inputs["Blue"])
    flat = tree.nodes.new("ShaderNodeEmission")
    tree.links.new(flat.outputs[0], tree.nodes["Material Output"].inputs["Surface"])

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

    for name, side in (("top", 1), ("bottom", -1)):
        camera.location.z = side * 50
        camera.rotation_euler.y = 0 if side == 1 else math.pi
        for channel, data in (("colour", base), ("finish", packed.outputs["Color"])):
            colour = channel == "colour"
            scene.view_settings.view_transform = "Standard" if colour else "Raw"
            scene.render.image_settings.file_format = "JPEG" if colour else "PNG"
            path = out / f"board-{name}-{channel}.{'jpg' if colour else 'png'}"
            scene.render.filepath = str(path)
            tree.links.new(data, flat.inputs["Color"])
            bpy.ops.render.render(write_still=True)
            strip_text(path)

    bpy.context.window.scene = previous
    bpy.data.objects.remove(camera, do_unlink=True)
    bpy.data.objects.remove(layers, do_unlink=True)
    bpy.data.scenes.remove(scene)
