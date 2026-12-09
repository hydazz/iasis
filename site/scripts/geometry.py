"""Shared CAD mesh imports and finishes for the website scenes."""

import math
from pathlib import Path

import bmesh
import bpy

SITE = Path(__file__).resolve().parents[1]
BUILD = SITE.parent / "build"
ASSETS = BUILD / "renders"


def material(name, color, metallic=0, roughness=0.5):
    mat = bpy.data.materials.new(name)
    mat.use_nodes = True
    shader = mat.node_tree.nodes.get("Principled BSDF")
    shader.inputs["Base Color"].default_value = (
        *(color if isinstance(color, tuple) else (color,) * 3),
        1,
    )
    shader.inputs["Metallic"].default_value = metallic
    shader.inputs["Roughness"].default_value = roughness
    return mat


def compact(obj):
    mesh = bmesh.new()
    mesh.from_mesh(obj.data)
    bmesh.ops.remove_doubles(mesh, verts=list(mesh.verts), dist=0.0005)
    bmesh.ops.dissolve_limit(
        mesh,
        angle_limit=math.radians(1.5),
        verts=list(mesh.verts),
        edges=list(mesh.edges),
        delimit={"MATERIAL"},
    )
    mesh.to_mesh(obj.data)
    mesh.free()
    obj.scale = (0.001,) * 3  # CAD assets are in mm, glTF uses metres.


def part(name, finish):
    bpy.ops.wm.stl_import(filepath=str(ASSETS / f"{name}.stl"))
    obj = bpy.context.object
    obj.data.materials.append(finish)
    compact(obj)
    return obj
