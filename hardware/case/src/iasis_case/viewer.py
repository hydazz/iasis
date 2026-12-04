"""Opaque case and board layers for OCP CAD Viewer."""

from typing import TYPE_CHECKING

from build123d import Color, Compound
from build123d.topology.shape_core import Shape
from ocp_vscode import Collapse, Render, set_viewer_config
from ocp_vscode import show as show_cad

from .case import display_pins, feet

if TYPE_CHECKING:
    from .case import Assembly


def _coloured(shape: Shape, colour: str) -> Compound:
    return Compound([shape], color=Color(colour))


def show(a: Assembly) -> None:
    """Show the base, populated PCB and each lid as opaque layers, with only the plain lid
    visible."""
    lay = a.lay
    pcb = {
        "Components": _coloured(Compound(list(lay.board.parts.values())), "#9a9a9a"),
        "Board": _coloured(lay.board.body, "#1f5e3c"),
        "Screws and inserts": _coloured(Compound(lay.hardware), "#9a9a9a"),
    }
    base = {
        "Body": _coloured(a.base, "#d6d8dc"),
        "Feet": _coloured(Compound(feet(lay)), "#353b39"),
    }
    if lay.battery is not None:
        base |= {
            "RTC battery envelope": _coloured(lay.battery.pack, "#427b8a"),
            "RTC lead space": _coloured(lay.battery.lead, "#b04b45"),
            "RTC plug space": _coloured(lay.battery.plug, "#353b39"),
        }
    states = {
        **{f"/Group/Base/{part}": [1, 1] for part in base},
        **{f"/Group/PCB/{part}": [1, 1] for part in pcb},
    }
    lids = {}
    for name, lid in a.lids.items():
        group = {
            "Body": _coloured(lid.part, "#d6d8dc"),
            "Markings": _coloured(lid.markings, "#23262a"),
            "Button": _coloured(a.cap, "#d6d8dc"),
        }
        if lid.module is not None:
            group["OLED pins"] = _coloured(Compound(display_pins(lay)), "#d6d8dc")
            group["Screen envelope"] = _coloured(lid.module, "#3d6fd1")
        label = name.upper() if name == "oled" else name.title()
        lids[label] = group
        for part in group:
            states[f"/Group/Lid/{label}/{part}"] = [1, 1] if name == "plain" else [0, 0]

    show_cad(
        base,
        pcb,
        lids,
        names=["Base", "PCB", "Lid"],
        alphas=[1.0] * 3,
        modes=[Render.ALL] * 3,
        transparent=False,
        default_opacity=1.0,
        collapse=Collapse.ROOT,
        tab="tree",
    )
    set_viewer_config(states=states)
